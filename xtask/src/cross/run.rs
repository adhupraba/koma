//! `cargo xtask windows` and `macos`: the gates of `ci` for the other systems, run on Linux
//! ([ADR-0069](../../../docs/adr/0069-local-windows-and-macos-checks.md)). An early warning, not a gate.

use super::{FFMPEG, MACOS_TARGET, WINDOWS_TARGET, XWIN, env, gaps, linux_only, setup};
use crate::exclusions::{self, Exclusion};
use crate::ffmpeg::{self, recipe::INSTALL};
use crate::gates::{
    CLIPPY_ARGS, DIFF_PATH, DOC_TEST_ARGS, Verdict, cargo, mutants_args, mutants_on_diff, report,
    run_gate, strings, write_less,
};
use crate::runner::{self, WINE};
use crate::system::{System, stdout_of};
use crate::tools::HostOs;
use std::io::Write;

/// Stops a test binary of the tests step that hangs after 300 s, and kills it ten seconds later when it ignores that.
/// Mutants have cargo-mutants' own limit, which `timeout` would defeat: it leaves the process group that is killed.
const TIMEOUT: &str = "timeout --kill-after=10 300";

/// The crate whose tests need a D3D12 device, which Wine does not open; clippy still checks it.
const RENDER: &str = "koma-render";

/// The files of [`RENDER`], whose mutants no test could catch here.
const RENDER_FILES: &str = "crates/koma-render/**";

/// Runs clippy, the tests under Wine, the doc tests and the mutants of the diff against `base` for Windows, and
/// stops at the first failure.
///
/// # Errors
/// Fails when a tool cannot be started, git or cargo-xwin fails, or a file cannot be read or written.
pub fn windows(
    os: HostOs,
    sys: &mut dyn System,
    out: &mut dyn Write,
    base: &str,
) -> anyhow::Result<bool> {
    let usable = linux_only(os)
        .and_then(|()| setup::ready(sys))
        .and_then(|()| gaps_current(sys))
        .and_then(|()| no_flags_of_the_user(sys));
    if let Err(reason) = usable {
        return Ok(report(out, "cross", &Verdict::Failed(Some(reason))));
    }
    let left_out = format!(
        "{RENDER}, {} tests and the mutants of the files they cover",
        gaps::GAPS.len()
    );
    report(
        out,
        &left_out,
        &Verdict::Skipped("Wine cannot run them, see xtask/src/cross/gaps.rs"),
    );
    let table = exclusions::load(sys)?;
    set_windows_environment(sys)?;
    for (name, args) in [
        ("clippy", strings(CLIPPY_ARGS)),
        ("tests", test_args()),
        ("doc tests", strings(DOC_TEST_ARGS)),
    ] {
        if !report(out, name, &cargo(sys, &args)?) {
            return Ok(false);
        }
    }
    let verdict = mutants_on_diff(sys, base, |sys| mutant_run(sys, &table))?;
    Ok(report(out, "mutants", &verdict))
}

/// Runs clippy for macOS. Without Apple's SDK nothing can be linked, so there are no tests.
///
/// # Errors
/// Fails when cargo-zigbuild cannot be started.
pub fn macos(os: HostOs, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool> {
    if let Err(reason) = linux_only(os) {
        return Ok(report(out, "cross", &Verdict::Failed(Some(reason))));
    }
    // Only the headers of the host's FFmpeg are used, for the bindings.
    if let Err(reason) = ffmpeg::ready(sys) {
        return Ok(report(out, "ffmpeg", &Verdict::Failed(Some(reason))));
    }
    let install = sys.absolute(INSTALL);
    sys.set_child_env("FFMPEG_DIR", &install);
    let mut args = strings(&["clippy", "--target", MACOS_TARGET]);
    args.extend(strings(&CLIPPY_ARGS[1..]));
    // cargo-zigbuild 0.22.3 refuses `cargo zigbuild clippy`, so it is called by its own name.
    let verdict = run_gate(sys, "cargo-zigbuild", &args)?;
    Ok(report(out, "clippy", &verdict))
}

fn gaps_current(sys: &dyn System) -> Result<(), String> {
    let stale = gaps::stale(sys);
    if stale.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the gap list in xtask/src/cross/gaps.rs names tests that are gone: {}",
            stale.join(", ")
        ))
    }
}

/// cargo prefers `RUSTFLAGS` to the variable of one target, in which cargo-xwin passes the linker and its libraries.
fn no_flags_of_the_user(sys: &dyn System) -> Result<(), String> {
    match sys.env_var("RUSTFLAGS") {
        Some(_) => {
            Err("RUSTFLAGS is set and would replace the flags for Windows; unset it".to_owned())
        }
        None => Ok(()),
    }
}

/// Makes plain cargo commands build for Windows and start what they build with Wine.
fn set_windows_environment(sys: &mut dyn System) -> anyhow::Result<()> {
    let cache = sys.absolute(XWIN);
    sys.set_child_env("XWIN_CACHE_DIR", &cache);
    // Without the architecture cargo-xwin would fetch the SDK for aarch64 too.
    let exports = stdout_of(
        sys,
        "cargo",
        &[
            "xwin",
            "env",
            "--target",
            WINDOWS_TARGET,
            "--xwin-arch",
            "x86_64",
        ],
    )?;
    let mut vars = env::parse_exports(&exports)?;
    // Ours come after cargo-xwin's, which name a runner too.
    vars.push(("FFMPEG_DIR".to_owned(), sys.absolute(FFMPEG)));
    vars.push(("CARGO_BUILD_TARGET".to_owned(), WINDOWS_TARGET.to_owned()));
    vars.extend(env::wine(sys));
    vars.push((
        runner::variable(WINDOWS_TARGET),
        format!("{TIMEOUT} {WINE}"),
    ));
    for (key, value) in vars {
        sys.set_child_env(&key, &value);
    }
    Ok(())
}

fn test_args() -> Vec<String> {
    let mut args = strings(&[
        "test",
        "--workspace",
        "--exclude",
        RENDER,
        "--all-targets",
        "--locked",
        "--no-fail-fast",
        "--",
    ]);
    args.extend(gaps::skip_args());
    args
}

/// Puts the test runner of the mutation gate between cargo and Wine and gives the arguments of cargo-mutants.
fn mutant_run(sys: &mut dyn System, table: &[Exclusion]) -> anyhow::Result<Vec<String>> {
    let test_runner = runner::copy(HostOs::Linux, sys)?;
    write_less(sys);
    sys.set_child_env(
        &runner::variable(WINDOWS_TARGET),
        &format!("{test_runner} {WINE}"),
    );
    let left_out = gaps::files()
        .into_iter()
        .chain([RENDER_FILES])
        .map(|glob| Exclusion {
            glob: glob.to_owned(),
            reason: "no test of it runs under Wine".to_owned(),
        });
    let excluded: Vec<Exclusion> = table.iter().cloned().chain(left_out).collect();
    let mut args = mutants_args(HostOs::Windows, Some(DIFF_PATH), None, false, &excluded);
    args.extend(gaps::skip_args());
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cross::gaps::tests::declared;
    use crate::cross::setup::tests::with_setup;
    use crate::exclusions;
    use crate::fake_system::FakeSystem;

    const EXE: &str = "/ws/target/debug/xtask";
    const TABLE: &str =
        "| Path | Reason | Added |\n|---|---|---|\n| `a.rs` | wiring | 2026-12-03 |\n";
    const XWIN_ENV: &str = "cargo xwin env --target x86_64-pc-windows-msvc --xwin-arch x86_64";
    const EXPORTS: &str = concat!(
        "export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=wine;\n",
        "export LIB='/ws/a b/lib;/ws/it'\\''s';\n",
        "unset RUSTFLAGS;\n",
    );
    const UNTRACKED: &str = "git ls-files --others --exclude-standard";
    const DIFF: &str = "git -c core.quotePath=false diff --merge-base HEAD --no-color --no-ext-diff --src-prefix=a/ --dst-prefix=b/";
    const RUST_DIFF: &str =
        "diff --git a/crates/koma-core/src/lib.rs b/crates/koma-core/src/lib.rs\n+// change\n";
    const CLIPPY: &str = "cargo clippy --workspace --all-targets --locked -- -D warnings";
    const DOC_TESTS: &str = "cargo test --workspace --doc --locked";
    const MACOS: &str = "cargo-zigbuild clippy --target aarch64-apple-darwin --workspace --all-targets --locked -- -D warnings";

    /// What every run says first.
    const LEFT_OUT: &str = "[skipped] koma-render, 49 tests and the mutants of the files they cover: \
                            Wine cannot run them, see xtask/src/cross/gaps.rs\n";

    fn tests_command() -> String {
        format!(
            "cargo test --workspace --exclude koma-render --all-targets --locked --no-fail-fast -- {}",
            gaps::skip_args().join(" ")
        )
    }

    fn mutants_command() -> String {
        let gap_files: String = gaps::files()
            .into_iter()
            .flat_map(|file| [" --exclude ", file])
            .collect();
        format!(
            "cargo mutants --workspace --output . --in-diff target/xtask/mutants.diff --exclude a.rs{gap_files} \
             --exclude crates/koma-render/** --exclude linux.rs --exclude macos.rs -- -- -Zunstable-options --fail-fast {}",
            gaps::skip_args().join(" ")
        )
    }

    /// A set-up machine whose working tree differs from `HEAD` by `diff`.
    fn machine(diff: &str) -> FakeSystem {
        with_setup(declared(""))
            .with_file(EXE, "program")
            .with_file(exclusions::PATH, TABLE)
            .with_capture(XWIN_ENV, EXPORTS)
            .with_capture(UNTRACKED, "")
            .with_capture(DIFF, diff)
    }

    fn check(sys: &mut FakeSystem) -> (bool, String) {
        let mut out = Vec::new();
        let passed = windows(HostOs::Linux, sys, &mut out, "HEAD").unwrap();
        (passed, String::from_utf8(out).unwrap())
    }

    fn ran(sys: &FakeSystem, start: &str) -> bool {
        sys.commands
            .iter()
            .any(|command| command.starts_with(start))
    }

    #[test]
    fn windows_runs_clippy_tests_doc_tests_and_mutants() {
        let mut sys = machine(RUST_DIFF);
        let (passed, printed) = check(&mut sys);
        assert!(passed);
        assert_eq!(
            sys.commands,
            [
                "[env] XWIN_CACHE_DIR=/ws/.ffmpeg/cross/xwin",
                XWIN_ENV,
                "[env] CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=wine",
                "[env] LIB=/ws/a b/lib;/ws/it's",
                "[env] FFMPEG_DIR=/ws/.ffmpeg/cross/ffmpeg",
                "[env] CARGO_BUILD_TARGET=x86_64-pc-windows-msvc",
                "[env] WINEPREFIX=/ws/.ffmpeg/cross/wine",
                "[env] WINEPATH=Z:/ws/.ffmpeg/cross/ffmpeg/bin",
                "[env] WINEDEBUG=-all",
                "[env] WINEDLLOVERRIDES=winedbg.exe=d;winemenubuilder.exe=d;mscoree=d;mshtml=d",
                "[env] RUST_TEST_THREADS=1",
                "[env] CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=timeout --kill-after=10 300 wine",
                CLIPPY,
                &tests_command(),
                DOC_TESTS,
                UNTRACKED,
                DIFF,
                "[remove] target/xtask/runner",
                "[copy] /ws/target/debug/xtask target/xtask/runner/xtask",
                "[env] CARGO_PROFILE_DEV_DEBUG=0",
                "[env] CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=/ws/target/xtask/runner/xtask test-runner wine",
                "[remove] mutants.out",
                &mutants_command(),
            ]
        );
        assert_eq!(
            printed,
            format!(
                "{LEFT_OUT}[ok] clippy (0.0 s)\n[ok] tests (0.0 s)\n[ok] doc tests (0.0 s)\n[ok] mutants (0.0 s)\n"
            )
        );
    }

    #[test]
    fn windows_tests_the_diff_from_the_base_it_is_given() {
        let diff = DIFF.replace("HEAD", "origin/main");
        let mut sys = machine(RUST_DIFF).with_capture(&diff, "");
        assert!(windows(HostOs::Linux, &mut sys, &mut Vec::new(), "origin/main").unwrap());
        assert!(ran(&sys, &diff));
    }

    #[test]
    fn windows_skips_the_mutants_of_a_diff_without_rust() {
        let mut sys = machine("diff --git a/README.md b/README.md\n");
        let (passed, printed) = check(&mut sys);
        assert!(passed);
        assert!(printed.ends_with("[skipped] mutants: no Rust changes\n"));
        assert!(!ran(&sys, "cargo mutants"));
        assert!(!ran(&sys, "[copy]"));
    }

    #[test]
    fn windows_stops_at_the_first_failing_step() {
        for (command, printed, later) in [
            (CLIPPY.to_owned(), "[FAILED] clippy\n", tests_command()),
            (
                tests_command(),
                "[ok] clippy (0.0 s)\n[FAILED] tests\n",
                DOC_TESTS.to_owned(),
            ),
            (
                DOC_TESTS.to_owned(),
                "[ok] clippy (0.0 s)\n[ok] tests (0.0 s)\n[FAILED] doc tests\n",
                UNTRACKED.to_owned(),
            ),
        ] {
            let mut sys = machine(RUST_DIFF).with_run(&command, false, 1);
            assert_eq!(check(&mut sys), (false, format!("{LEFT_OUT}{printed}")));
            assert!(!ran(&sys, &later), "{later}");
        }
        let mut sys = machine(RUST_DIFF).with_run(&mutants_command(), false, 1);
        let (passed, printed) = check(&mut sys);
        assert!(!passed);
        assert!(printed.ends_with("[FAILED] mutants\n"));
    }

    #[test]
    fn windows_keeps_the_mutation_budget() {
        let mut sys = machine(RUST_DIFF).with_run(&mutants_command(), true, 901);
        let (passed, printed) = check(&mut sys);
        assert!(!passed);
        assert!(printed.ends_with(
            "[FAILED] mutants: took 901.0 s, over the 900 s budget; split the change\n"
        ));
    }

    #[test]
    fn windows_refuses_without_the_setup() {
        let mut sys = declared("");
        let (passed, printed) = check(&mut sys);
        assert!(!passed);
        assert_eq!(
            printed,
            "[FAILED] cross: the Windows SDK is missing; run cargo xtask cross-setup --accept-microsoft-license\n"
        );
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn windows_refuses_flags_that_would_replace_those_for_windows() {
        let mut sys = machine(RUST_DIFF).with_env("RUSTFLAGS", "-Cdebuginfo=0");
        assert_eq!(
            check(&mut sys),
            (
                false,
                "[FAILED] cross: RUSTFLAGS is set and would replace the flags for Windows; unset it\n"
                    .to_owned()
            )
        );
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn windows_refuses_a_gap_list_with_a_test_that_is_gone() {
        let mut sys = with_setup(declared("list_does_not_follow_links"));
        let (passed, printed) = check(&mut sys);
        assert!(!passed);
        assert_eq!(
            printed,
            "[FAILED] cross: the gap list in xtask/src/cross/gaps.rs names tests that are gone: \
             local::tests::list_does_not_follow_links (crates/koma-sources/src/local.rs)\n"
        );
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn both_checks_run_on_linux_only() {
        let refused =
            "[FAILED] cross: runs on Linux only; on this system `cargo xtask ci` does the job\n";
        for os in [HostOs::MacOs, HostOs::Windows] {
            let mut sys = machine(RUST_DIFF).with_ffmpeg_build();
            let mut out = Vec::new();
            assert!(!windows(os, &mut sys, &mut out, "HEAD").unwrap());
            assert!(!macos(os, &mut sys, &mut out).unwrap());
            assert_eq!(String::from_utf8(out).unwrap(), refused.repeat(2));
            assert!(sys.commands.is_empty());
        }
    }

    #[test]
    fn a_step_of_windows_that_cannot_be_done_is_an_error() {
        for (sys, message) in [
            (
                machine(RUST_DIFF).with_unreadable(exclusions::PATH),
                "cannot read docs/testing/coverage-exclusions.md",
            ),
            (
                machine(RUST_DIFF).with_failed_capture(XWIN_ENV, "no SDK"),
                "`cargo xwin env --target x86_64-pc-windows-msvc --xwin-arch x86_64` failed: no SDK",
            ),
            (
                machine(RUST_DIFF).with_capture(XWIN_ENV, "surprise\n"),
                "cannot read this line of `cargo xwin env`: surprise",
            ),
            (
                machine(RUST_DIFF).with_unstartable(CLIPPY),
                "cannot start `cargo clippy --workspace --all-targets --locked -- -D warnings`",
            ),
            (
                machine(RUST_DIFF).with_failed_capture(UNTRACKED, "broken"),
                "`git ls-files --others --exclude-standard` failed: broken",
            ),
            (
                machine(RUST_DIFF).with_unwritable("target/xtask/runner"),
                "cannot remove target/xtask/runner",
            ),
        ] {
            let mut sys = sys;
            let error = windows(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD").unwrap_err();
            assert_eq!(error.to_string(), message);
        }
    }

    fn check_macos(sys: &mut FakeSystem) -> (bool, String) {
        let mut out = Vec::new();
        let passed = macos(HostOs::Linux, sys, &mut out).unwrap();
        (passed, String::from_utf8(out).unwrap())
    }

    #[test]
    fn macos_runs_clippy_against_the_headers_of_the_host() {
        let mut sys = FakeSystem::default().with_ffmpeg_build();
        assert_eq!(
            check_macos(&mut sys),
            (true, "[ok] clippy (0.0 s)\n".to_owned())
        );
        assert_eq!(
            sys.commands,
            ["[env] FFMPEG_DIR=/ws/.ffmpeg/install", MACOS]
        );
    }

    #[test]
    fn macos_fails_with_its_clippy() {
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_run(MACOS, false, 1);
        assert_eq!(
            check_macos(&mut sys),
            (false, "[FAILED] clippy\n".to_owned())
        );
    }

    #[test]
    fn macos_refuses_a_missing_ffmpeg_build() {
        let mut sys = FakeSystem::default().with_file(crate::ffmpeg::PINS_PATH, "pins");
        assert_eq!(
            check_macos(&mut sys),
            (
                false,
                "[FAILED] ffmpeg: not built for the current pins; run cargo xtask ffmpeg build\n"
                    .to_owned()
            )
        );
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn macos_that_cannot_start_is_an_error() {
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_unstartable(MACOS);
        let error = macos(HostOs::Linux, &mut sys, &mut Vec::new()).unwrap_err();
        assert_eq!(error.to_string(), format!("cannot start `{MACOS}`"));
    }
}
