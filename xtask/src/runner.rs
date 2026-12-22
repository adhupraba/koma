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

/// The xtask command cargo starts test binaries with.
pub const COMMAND: &str = "test-runner";

/// Where the copy of xtask lives, so that a mutant of xtask cannot replace the runner.
pub const FOLDER: &str = "target/xtask/runner";

/// Copies this program out of the build folder and makes every later cargo command start test binaries through it.
///
/// Cargo splits the runner at spaces; `cargo xtask ffmpeg build` already refuses a workspace path with one.
///
/// # Errors
/// Fails when the running program or the host triple is unknown, or the program cannot be copied.
pub fn install(os: HostOs, sys: &mut dyn System) -> anyhow::Result<()> {
    let exe = sys.current_exe().context("cannot find the xtask program")?;
    let version = stdout_of(sys, "rustc", &["-vV"])?;
    let host = version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .context("`rustc -vV` names no host")?;
    let variable = format!(
        "CARGO_TARGET_{}_RUNNER",
        host.to_uppercase().replace(['-', '.'], "_")
    );
    let suffix = if os == HostOs::Windows { ".exe" } else { "" };
    let copy = format!("{FOLDER}/xtask{suffix}");
    // A new file, not an overwrite: macOS kills a signed program whose file was rewritten in place.
    remove_dir_if_present(sys, FOLDER).with_context(|| format!("cannot remove {FOLDER}"))?;
    sys.copy(&exe, &copy)
        .with_context(|| format!("cannot copy {exe}"))?;
    let runner = format!("{} {COMMAND}", sys.absolute(&copy));
    sys.set_child_env(&variable, &runner);
    Ok(())
}

/// Whether a line of a test binary's output is libtest's summary of a failed run.
#[must_use]
pub fn reports_failure(line: &[u8]) -> bool {
    line.starts_with(b"test result: FAILED.")
}

/// Runs a test binary in the folder cargo started the runner in, with `RUSTC_BOOTSTRAP` set, and says whether it
/// passed.
///
/// A failed binary is killed as soon as libtest has printed its summary. With `--fail-fast` libtest returns while
/// other tests are still running, and a process that exits then can crash or, with GPU tests, hang (seen on Linux,
/// 2026-12-22), which the mutation gate would report as a timeout.
///
/// # Errors
/// Fails when the binary cannot be started.
pub fn run(sys: &mut dyn System, program: &str, args: &[String]) -> anyhow::Result<bool> {
    sys.set_child_env("RUSTC_BOOTSTRAP", "1");
    let outcome = sys
        .run_here(program, args, reports_failure)
        .with_context(|| format!("cannot start {program}"))?;
    Ok(outcome.success)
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

    #[test]
    fn run_sets_rustc_bootstrap_and_keeps_the_folder() {
        let mut sys = FakeSystem::default();
        assert!(run(&mut sys, "/ws/t", &["-q".to_owned()]).unwrap());
        assert_eq!(sys.commands, ["[env] RUSTC_BOOTSTRAP=1", "[here] /ws/t -q"]);
    }

    #[test]
    fn run_reports_a_failed_test_binary() {
        let mut sys = FakeSystem::default().with_run("/ws/t", false, 0);
        assert!(!run(&mut sys, "/ws/t", &[]).unwrap());
    }

    #[test]
    fn run_fails_a_binary_as_soon_as_libtest_reports_a_failure() {
        // Such a binary may hang while it exits, so its own exit status never arrives.
        let mut sys = FakeSystem::default().with_output(
            "/ws/t",
            b"test a ... FAILED\ntest result: FAILED. 0 passed; 1 failed\n",
        );
        assert!(!run(&mut sys, "/ws/t", &[]).unwrap());
        let mut sys =
            FakeSystem::default().with_output("/ws/t", b"test result: ok. 1 passed; 0 failed\n");
        assert!(run(&mut sys, "/ws/t", &[]).unwrap());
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
    fn run_fails_when_the_binary_cannot_start() {
        let mut sys = FakeSystem::default().with_unstartable("/ws/t");
        let error = run(&mut sys, "/ws/t", &[]).unwrap_err();
        assert_eq!(error.to_string(), "cannot start /ws/t");
    }
}
