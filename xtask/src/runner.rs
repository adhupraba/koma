//! The cargo target runner of the mutation gate
//! ([ADR-0054](../../docs/adr/0054-cargo-test-with-fail-fast-for-every-mutant.md)).
//!
//! libtest stops at the first failing test only with `-Z unstable-options --fail-fast`, which the pinned stable
//! toolchain accepts when `RUSTC_BOOTSTRAP` is set in the test process. Setting it for cargo would hand it to every
//! build script too, so cargo starts each test binary through this program instead. It has to be Koma's own: macOS
//! removes `DYLD_LIBRARY_PATH`, which the tests need for FFmpeg, from system programs, and Windows has no `env`.

use crate::system::{System, remove_dir_if_present, stdout_of};
use crate::tools::HostOs;
use anyhow::Context;
use std::io::Write;
use std::time::SystemTime;

/// The xtask command cargo starts test binaries with.
pub const COMMAND: &str = "test-runner";

/// The program that starts Windows test binaries on Linux; the runner is then given the binary as its first argument.
pub const WINE: &str = "wine";

/// Where the copy of xtask lives, so that a mutant of xtask cannot replace the runner.
pub const FOLDER: &str = "target/xtask/runner";

/// Copies this program out of the build folder and makes every later cargo command start test binaries through it.
///
/// Cargo splits the runner at spaces; `cargo xtask ffmpeg build` already refuses a workspace path with one.
///
/// # Errors
/// Fails when the running program or the host triple is unknown, or the program cannot be copied.
pub fn install(os: HostOs, sys: &mut dyn System) -> anyhow::Result<()> {
    let version = stdout_of(sys, "rustc", &["-vV"])?;
    let host = version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .context("`rustc -vV` names no host")?;
    let runner = copy(os, sys)?;
    sys.set_child_env(&variable(host), &runner);
    Ok(())
}

/// The variable that names cargo's runner for `target`.
#[must_use]
pub fn variable(target: &str) -> String {
    format!(
        "CARGO_TARGET_{}_RUNNER",
        target.to_uppercase().replace(['-', '.'], "_")
    )
}

/// Copies this program out of the build folder and returns the command that starts a test binary through the copy.
///
/// # Errors
/// Fails when the running program is unknown or cannot be copied.
pub fn copy(os: HostOs, sys: &mut dyn System) -> anyhow::Result<String> {
    let exe = sys.current_exe().context("cannot find the xtask program")?;
    let suffix = if os == HostOs::Windows { ".exe" } else { "" };
    let copy = format!("{FOLDER}/xtask{suffix}");
    // A new file, not an overwrite: macOS kills a signed program whose file was rewritten in place.
    remove_dir_if_present(sys, FOLDER).with_context(|| format!("cannot remove {FOLDER}"))?;
    sys.copy(&exe, &copy)
        .with_context(|| format!("cannot copy {exe}"))?;
    Ok(format!("{} {COMMAND}", sys.absolute(&copy)))
}

/// How libtest's summary of a failed run starts.
const FAILED_SUMMARY: &str = "test result: FAILED.";

/// How the runner's line about a test binary that failed without that summary starts.
pub const ABNORMAL_EXIT: &str = "xtask test-runner: the test binary failed without a test summary:";

/// Whether a line of a test binary's output is libtest's summary of a failed run.
#[must_use]
pub fn reports_failure(line: &[u8]) -> bool {
    line.starts_with(FAILED_SUMMARY.as_bytes())
}

/// Whether a line of a mutant's log shows that a test binary ran and failed: libtest's summary, or the runner's line
/// for one that crashed or exited before it.
#[must_use]
pub fn shows_failure(line: &str) -> bool {
    line.starts_with(FAILED_SUMMARY) || line.starts_with(ABNORMAL_EXIT)
}

/// The arguments the mutation gate gives every test binary.
pub const TEST_ARGS: &[&str] = &["-Zunstable-options", "--fail-fast"];

/// Whether these are the arguments of a mutation gate: [`TEST_ARGS`], followed at most by tests left out with
/// `--skip`, which both runs keep. Under Wine the test binary comes first.
fn from_the_gate(program: &str, args: &[String]) -> bool {
    let args = if program == WINE {
        args.get(1..).unwrap_or_default()
    } else {
        args
    };
    args.split_at_checked(TEST_ARGS.len())
        .is_some_and(|(gate, left_out)| {
            gate == TEST_ARGS
                && left_out
                    .chunks(2)
                    .all(|pair| matches!(pair, [flag, _] if flag == "--skip"))
        })
}

/// The argument lists to start a test binary with, one after the other.
///
/// A mutant is mostly caught by the tests of the module it is in, so the gate's arguments become two runs: the tests
/// of the module written last, then all others. libtest matches the filter and `--skip` the same way, as parts of the
/// full test name, so the two runs hold every test exactly once. A wrong module only costs time.
fn runs(sys: &dyn System, program: &str, args: &[String]) -> Vec<Vec<String>> {
    let module = from_the_gate(program, args).then(|| module_to_run_first(sys));
    let Some(module) = module.flatten() else {
        return vec![args.to_vec()];
    };
    let filter = format!("{module}::tests::");
    vec![
        [args, std::slice::from_ref(&filter)].concat(),
        [args, &["--skip".to_owned(), filter.clone()]].concat(),
    ]
}

/// The module of the package's source file written last, which under cargo-mutants is the mutated one (`None`
/// outside a package, or when there is no module to name). cargo names the package folder in `CARGO_MANIFEST_DIR`.
fn module_to_run_first(sys: &dyn System) -> Option<String> {
    let src = format!("{}/src", sys.env_var("CARGO_MANIFEST_DIR")?);
    let mut files = Vec::new();
    source_files(sys, &src, "", &mut files);
    let (_, newest) = files.into_iter().max()?;
    module_with_tests(sys, &src, &newest)
}

/// Adds each `.rs` file below `folder` with the time it was written; `prefix` is the folder's path inside `src`,
/// and the names are without `.rs`.
fn source_files(
    sys: &dyn System,
    folder: &str,
    prefix: &str,
    found: &mut Vec<(SystemTime, String)>,
) {
    // A file that is not Rust source cannot be listed and adds nothing.
    for name in sys.list_dir(folder).unwrap_or_default() {
        let path = format!("{folder}/{name}");
        if let Some(stem) = name.strip_suffix(".rs") {
            if let Ok(written) = sys.modified(&path) {
                found.push((written, format!("{prefix}{stem}")));
            }
        } else {
            source_files(sys, &path, &format!("{prefix}{name}/"), found);
        }
    }
}

/// The module of `file`, or its closest parent, that declares a `tests` module; `None` for the crate root, whose
/// filter would match every module's tests.
fn module_with_tests(sys: &dyn System, src: &str, file: &str) -> Option<String> {
    let mut parts: Vec<&str> = file.split('/').collect();
    if parts.last() == Some(&"mod") {
        parts.pop();
    }
    if matches!(parts[..], ["lib" | "main"]) {
        return None;
    }
    let declares_tests = |file: String| {
        sys.read_to_string(&file)
            .is_ok_and(|text| text.contains("mod tests"))
    };
    while !parts.is_empty() {
        let path = format!("{src}/{}", parts.join("/"));
        if declares_tests(format!("{path}.rs")) || declares_tests(format!("{path}/mod.rs")) {
            return Some(parts.join("::"));
        }
        parts.pop();
    }
    None
}

/// Runs a test binary in the folder cargo started the runner in, with `RUSTC_BOOTSTRAP` set, and says whether it
/// passed.
///
/// A failed binary is killed as soon as libtest has printed its summary. With `--fail-fast` libtest returns while
/// other tests are still running, and a process that exits then can crash or, with GPU tests, hang (seen on Linux,
/// 2026-12-22), which the mutation gate would report as a timeout. A binary that fails without the summary ends by
/// itself, and a line on `out` says how.
///
/// # Errors
/// Fails when the binary cannot be started or waited for.
pub fn run(
    sys: &mut dyn System,
    program: &str,
    args: &[String],
    out: &mut dyn Write,
) -> anyhow::Result<bool> {
    sys.set_child_env("RUSTC_BOOTSTRAP", "1");
    for args in runs(sys, program, args) {
        if !run_once(sys, program, &args, out)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn run_once(
    sys: &mut dyn System,
    program: &str,
    args: &[String],
    out: &mut dyn Write,
) -> anyhow::Result<bool> {
    let ended = sys
        .run_here(program, args, reports_failure)
        .with_context(|| format!("cannot run {program}"))?;
    if let (false, Some(status)) = (ended.success, &ended.status) {
        // On a line of its own, whatever the binary left unfinished.
        let _ = writeln!(out, "\n{ABNORMAL_EXIT} {status}");
    }
    Ok(ended.success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    const EXE: &str = "/ws/target/debug/xtask";

    fn system(host: &str) -> FakeSystem {
        FakeSystem::default()
            .with_file(EXE, "program")
            .with_capture(
                "rustc -vV",
                &format!("rustc 1.95.0\nhost: {host}\nrelease: 1.95.0\n"),
            )
    }

    #[test]
    fn install_copies_the_program_and_names_it_as_the_target_runner() {
        let mut sys = system("x86_64-unknown-linux-gnu");
        install(HostOs::Linux, &mut sys).unwrap();
        assert_eq!(
            sys.commands,
            [
                "rustc -vV",
                "[remove] target/xtask/runner",
                "[copy] /ws/target/debug/xtask target/xtask/runner/xtask",
                "[env] CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER=/ws/target/xtask/runner/xtask test-runner",
            ]
        );
        assert_eq!(
            sys.read_to_string("target/xtask/runner/xtask").unwrap(),
            "program"
        );
    }

    #[test]
    fn install_names_the_windows_program_and_the_macos_triple() {
        let mut sys = system("x86_64-pc-windows-msvc").with_windows_root();
        install(HostOs::Windows, &mut sys).unwrap();
        assert_eq!(
            sys.commands.last().unwrap(),
            r"[env] CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=C:\ws\target\xtask\runner\xtask.exe test-runner"
        );
        let mut sys = system("aarch64-apple-darwin");
        install(HostOs::MacOs, &mut sys).unwrap();
        assert_eq!(
            sys.commands.last().unwrap(),
            "[env] CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER=/ws/target/xtask/runner/xtask test-runner"
        );
    }

    #[test]
    fn install_needs_the_host_triple() {
        let mut sys = FakeSystem::default()
            .with_file(EXE, "program")
            .with_capture("rustc -vV", "rustc 1.95.0\n");
        let error = install(HostOs::Linux, &mut sys).unwrap_err();
        assert_eq!(error.to_string(), "`rustc -vV` names no host");
    }

    #[test]
    fn install_fails_when_rustc_cannot_start() {
        let error = install(HostOs::Linux, &mut FakeSystem::default()).unwrap_err();
        assert_eq!(error.to_string(), "cannot start rustc");
    }

    #[test]
    fn install_fails_when_the_program_is_unknown() {
        let mut sys = system("a-b").without_current_exe();
        let error = install(HostOs::Linux, &mut sys).unwrap_err();
        assert_eq!(error.to_string(), "cannot find the xtask program");
    }

    #[test]
    fn install_fails_when_the_old_runner_stays() {
        let mut sys = system("a-b").with_unwritable(FOLDER);
        let error = install(HostOs::Linux, &mut sys).unwrap_err();
        assert_eq!(error.to_string(), "cannot remove target/xtask/runner");
    }

    #[test]
    fn install_fails_when_the_copy_fails() {
        let mut sys = system("a-b").with_unwritable("target/xtask/runner/xtask");
        let error = install(HostOs::Linux, &mut sys).unwrap_err();
        assert_eq!(error.to_string(), "cannot copy /ws/target/debug/xtask");
    }

    fn summary(passed: bool) -> &'static [u8] {
        if passed {
            b"test result: ok. 1 passed; 0 failed\n"
        } else {
            b"test a ... FAILED\ntest result: FAILED. 0 passed; 1 failed\n"
        }
    }

    /// Runs the runner for `/ws/t` and returns its verdict and what it added to the output.
    fn verdict(sys: &mut FakeSystem) -> (bool, String) {
        let mut out = Vec::new();
        let passed = run(sys, "/ws/t", &[], &mut out).unwrap();
        (passed, String::from_utf8(out).unwrap())
    }

    #[test]
    fn run_sets_rustc_bootstrap_and_keeps_the_folder() {
        let mut sys = FakeSystem::default();
        assert!(run(&mut sys, "/ws/t", &["-q".to_owned()], &mut Vec::new()).unwrap());
        assert_eq!(sys.commands, ["[env] RUSTC_BOOTSTRAP=1", "[here] /ws/t -q"]);
    }

    #[test]
    fn run_adds_nothing_when_the_summary_tells_the_result() {
        // A binary with a failed summary may hang while it exits, so its own exit status never arrives.
        let mut sys = FakeSystem::default().with_output("/ws/t", summary(false));
        assert_eq!(verdict(&mut sys), (false, String::new()));
        let mut sys = FakeSystem::default().with_output("/ws/t", summary(true));
        assert_eq!(verdict(&mut sys), (true, String::new()));
    }

    #[test]
    fn run_says_how_a_binary_without_a_summary_failed() {
        let mut sys = FakeSystem::default().with_run("/ws/t", false, 0);
        let (passed, added) = verdict(&mut sys);
        assert!(!passed);
        assert_eq!(
            added,
            "\nxtask test-runner: the test binary failed without a test summary: exit status: 101\n"
        );
        assert!(shows_failure(added.trim_start()));
    }

    #[test]
    fn only_the_failed_summary_reports_a_failure() {
        assert!(reports_failure(
            b"test result: FAILED. 0 passed; 1 failed\n"
        ));
        assert!(!reports_failure(b"test result: ok. 1 passed\n"));
        assert!(!reports_failure(b"test a ... FAILED\n"));
        assert!(!reports_failure(b"  test result: FAILED. quoted\n"));
    }

    #[test]
    fn a_failure_is_shown_by_the_summary_or_the_runner() {
        assert!(shows_failure("test result: FAILED. 0 passed; 1 failed"));
        assert!(shows_failure(&format!("{ABNORMAL_EXIT} signal: 11")));
        assert!(!shows_failure("test result: ok. 1 passed"));
        assert!(!shows_failure("-test result: FAILED."));
        assert!(!shows_failure("error: could not execute process"));
    }

    const PACKAGE: &str = "/ws/crates/k";

    const GATE: &str = "/ws/t -Zunstable-options --fail-fast";

    fn gate_args() -> Vec<String> {
        TEST_ARGS.iter().map(|&arg| arg.to_owned()).collect()
    }

    /// A package whose source files are written in the order given, each with its text.
    fn package(files: &[(&str, &str)]) -> FakeSystem {
        let mut sys = FakeSystem::default().with_env("CARGO_MANIFEST_DIR", PACKAGE);
        for (written, (file, text)) in (1..).zip(files) {
            let path = format!("{PACKAGE}/src/{file}");
            sys = sys.with_file(&path, text).with_modified(&path, written);
        }
        sys
    }

    fn tried(sys: &mut FakeSystem) -> bool {
        run(sys, "/ws/t", &gate_args(), &mut Vec::new()).unwrap()
    }

    /// The module whose tests run first, taken from the commands of a passing run.
    fn first(files: &[(&str, &str)]) -> Option<String> {
        let mut sys = package(files);
        assert!(tried(&mut sys));
        if sys.commands[1..] == [format!("[here] {GATE}")] {
            return None;
        }
        let filter = sys.commands[1]
            .strip_prefix(&format!("[here] {GATE} "))
            .unwrap()
            .to_owned();
        assert_eq!(
            sys.commands[1..],
            [
                format!("[here] {GATE} {filter}"),
                format!("[here] {GATE} --skip {filter}"),
            ]
        );
        Some(filter)
    }

    const TESTED: &str = "#[cfg(test)]\nmod tests {}\n";

    #[test]
    fn run_starts_with_the_module_written_last_and_then_runs_all_others() {
        let files = [("lib.rs", ""), ("blur.rs", TESTED), ("glass.rs", TESTED)];
        assert_eq!(first(&files).as_deref(), Some("glass::tests::"));
        let files = [("glass.rs", TESTED), ("blur.rs", TESTED)];
        assert_eq!(first(&files).as_deref(), Some("blur::tests::"));
    }

    #[test]
    fn the_module_follows_the_path_of_the_file() {
        for (files, module) in [
            (&[("a/b.rs", TESTED)][..], "a::b::tests::"),
            (&[("interop/mod.rs", TESTED)], "interop::tests::"),
            (
                &[("demux/tests.rs", ""), ("demux.rs", "mod tests;")],
                "demux::tests::",
            ),
            (
                &[("demux.rs", "mod tests;"), ("demux/tests.rs", "")],
                "demux::tests::",
            ),
            // A file without tests of its own is tested by a parent module.
            (
                &[("core.rs", "mod tests;"), ("core/film.rs", "")],
                "core::tests::",
            ),
            (
                &[("ffi/mod.rs", TESTED), ("ffi/deep/io.rs", "")],
                "ffi::tests::",
            ),
        ] {
            assert_eq!(first(files).as_deref(), Some(module), "{files:?}");
        }
    }

    #[test]
    fn a_file_without_a_module_to_name_leaves_one_run() {
        // The filter of the crate root, `tests::`, would match every module's tests.
        for files in [
            &[("lib.rs", TESTED)][..],
            &[("main.rs", TESTED)],
            &[("tests.rs", "")],
            &[("lib.rs", TESTED), ("ffi/io.rs", "")],
            &[("notes.md", TESTED)],
            &[],
        ] {
            assert_eq!(first(files), None, "{files:?}");
        }
    }

    #[test]
    fn a_file_whose_time_is_unknown_is_passed_over() {
        let unknown = format!("{PACKAGE}/src/glass.rs");
        let mut sys = package(&[("blur.rs", TESTED)]).with_file(&unknown, TESTED);
        assert!(tried(&mut sys));
        assert_eq!(sys.commands[1], format!("[here] {GATE} blur::tests::"));
    }

    #[test]
    fn outside_a_package_there_is_one_run() {
        let mut sys = FakeSystem::default();
        assert!(tried(&mut sys));
        assert_eq!(sys.commands[1..], [format!("[here] {GATE}")]);
    }

    #[test]
    fn other_arguments_than_the_gates_are_passed_on_once() {
        // A filter of the caller's own would widen the first run and break the split.
        let mut sys = package(&[("glass.rs", TESTED)]);
        let args = ["blur".to_owned()];
        assert!(run(&mut sys, "/ws/t", &args, &mut Vec::new()).unwrap());
        assert_eq!(sys.commands[1..], ["[here] /ws/t blur"]);
    }

    #[test]
    fn a_failure_in_the_first_run_ends_it() {
        let command = format!("{GATE} glass::tests::");
        let mut sys = package(&[("glass.rs", TESTED)]).with_output(&command, summary(false));
        assert!(!tried(&mut sys));
        assert_eq!(sys.commands[1..], [format!("[here] {command}")]);
    }

    #[test]
    fn a_failure_in_the_second_run_fails_the_binary() {
        let command = format!("{GATE} --skip glass::tests::");
        let mut sys = package(&[("glass.rs", TESTED)]).with_output(&command, summary(false));
        assert!(!tried(&mut sys));
        assert_eq!(sys.commands.len(), 3);
    }

    #[test]
    fn either_run_says_how_it_ended_without_a_summary() {
        for command in [
            format!("{GATE} glass::tests::"),
            format!("{GATE} --skip glass::tests::"),
        ] {
            let mut sys = package(&[("glass.rs", TESTED)]).with_run(&command, false, 0);
            let mut out = Vec::new();
            assert!(!run(&mut sys, "/ws/t", &gate_args(), &mut out).unwrap());
            let added = String::from_utf8(out).unwrap();
            assert!(shows_failure(added.trim_start()), "{command}: {added}");
            assert_eq!(sys.commands.last().unwrap(), &format!("[here] {command}"));
        }
    }

    fn owned(args: &[&str]) -> Vec<String> {
        args.iter().map(|&arg| arg.to_owned()).collect()
    }

    /// The commands of a passing run of `program` in a package whose module `glass` was written last.
    fn started_with(program: &str, args: &[&str]) -> Vec<String> {
        let mut sys = package(&[("glass.rs", TESTED)]);
        assert!(run(&mut sys, program, &owned(args), &mut Vec::new()).unwrap());
        sys.commands.split_off(1)
    }

    #[test]
    fn tests_left_out_keep_the_two_runs() {
        assert_eq!(
            started_with(
                "/ws/t",
                &[
                    "-Zunstable-options",
                    "--fail-fast",
                    "--skip",
                    "a",
                    "--skip",
                    "b"
                ]
            ),
            [
                format!("[here] {GATE} --skip a --skip b glass::tests::"),
                format!("[here] {GATE} --skip a --skip b --skip glass::tests::"),
            ]
        );
    }

    #[test]
    fn under_wine_the_gates_arguments_follow_the_test_binary() {
        let start = "[here] wine t.exe -Zunstable-options --fail-fast --skip a";
        assert_eq!(
            started_with(
                WINE,
                &["t.exe", "-Zunstable-options", "--fail-fast", "--skip", "a"]
            ),
            [
                format!("{start} glass::tests::"),
                format!("{start} --skip glass::tests::"),
            ]
        );
    }

    #[test]
    fn anything_but_tests_left_out_after_the_gates_arguments_leaves_one_run() {
        for args in [
            &["-Zunstable-options", "--fail-fast", "blur"][..],
            &["-Zunstable-options", "--fail-fast", "--skip"],
            &["-Zunstable-options", "--fail-fast", "--exact", "a"],
            &["-Zunstable-options"],
        ] {
            assert_eq!(
                started_with("/ws/t", args),
                [format!("[here] /ws/t {}", args.join(" "))],
                "{args:?}"
            );
        }
        // Without Wine the first argument is one of the test binary's own, and Wine needs the binary.
        let args = ["x", "-Zunstable-options", "--fail-fast"];
        assert_eq!(started_with("/ws/t", &args).len(), 1);
        assert_eq!(started_with(WINE, &args[1..]).len(), 1);
        assert_eq!(started_with(WINE, &[]), ["[here] wine"]);
    }

    #[test]
    fn run_fails_when_the_binary_cannot_start() {
        let mut sys = FakeSystem::default().with_unstartable("/ws/t");
        let error = run(&mut sys, "/ws/t", &[], &mut Vec::new()).unwrap_err();
        assert_eq!(error.to_string(), "cannot run /ws/t");
    }
}
