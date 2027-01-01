//! Development automation for Koma: `cargo xtask <command>`.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod cli;
pub mod cross;
pub mod docs;
pub mod exclusions;
pub mod features;
pub mod ffmpeg;
pub mod gates;
pub mod identity;
pub mod os_files;
pub mod package;
pub mod perf;
pub mod real_system;
pub mod release;
pub mod runner;
pub mod sign;
pub mod system;
pub mod tokens;
pub mod tools;

#[cfg(test)]
mod fake_system;

use std::io::Write;
use std::process::ExitCode;

pub use real_system::RealSystem;
pub use system::System;

/// Runs the command named by `args` (the arguments after the program name).
///
/// Exit codes: 0 when the command passes, 1 when it fails or errors, 2 for a usage error.
pub fn run(args: &[String], sys: &mut dyn System, out: &mut dyn Write) -> ExitCode {
    let command = match cli::parse(args) {
        Ok(command) => command,
        Err(usage) => {
            let _ = writeln!(out, "{usage}");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        cli::Command::Ci {
            base,
            shard,
            in_place,
            no_mutants,
        } => tools::HostOs::current()
            .and_then(|os| gates::ci(os, sys, out, &base, shard.as_deref(), in_place, no_mutants)),
        cli::Command::Mutants {
            base,
            shard,
            in_place,
        } => tools::HostOs::current()
            .and_then(|os| gates::mutants(os, sys, out, &base, shard.as_deref(), in_place)),
        cli::Command::CheckExclusions => {
            exclusions::check(sys, out).map(|exclusions| exclusions.is_some())
        }
        cli::Command::CheckDocs => docs::check(sys, out),
        cli::Command::CheckIdentity => identity::check(sys, out),
        cli::Command::CheckFeatures => features::check(sys, out),
        cli::Command::CheckOsFiles => os_files::check(sys, out),
        cli::Command::LintTokens => tokens::check(sys, out),
        cli::Command::MutantsFull { shard } => tools::HostOs::current()
            .and_then(|os| gates::mutants_full(os, sys, out, shard.as_deref())),
        cli::Command::FfmpegBuild => tools::HostOs::current().and_then(|os| {
            tools::HostArch::current().and_then(|arch| ffmpeg::build(os, arch, sys, out))
        }),
        cli::Command::FfmpegEnv => tools::HostOs::current().map(|os| {
            let _ = write!(out, "{}", ffmpeg::render(os, &ffmpeg::environment(os, sys)));
            true
        }),
        cli::Command::CrossSetup { accept_license } => {
            tools::HostOs::current().and_then(|os| cross::setup::run(os, accept_license, sys, out))
        }
        cli::Command::Windows { base } => {
            tools::HostOs::current().and_then(|os| cross::run::windows(os, sys, out, &base))
        }
        cli::Command::Macos => {
            tools::HostOs::current().and_then(|os| cross::run::macos(os, sys, out))
        }
        cli::Command::Perf { save } => {
            tools::HostOs::current().and_then(|os| perf::run(os, save.as_deref(), sys, out))
        }
        cli::Command::Package => tools::HostOs::current()
            .and_then(|os| {
                tools::HostArch::current()
                    .and_then(|arch| package::run(os, arch, env!("CARGO_PKG_VERSION"), sys, out))
            })
            .map(|()| true),
        cli::Command::ReleaseCheck { tag } => {
            release::check(&tag, env!("CARGO_PKG_VERSION"), sys, out)
        }
        cli::Command::SignWindows { path } => sign::windows(&path, sys, out),
        cli::Command::TestRunner { program, args } => runner::run(sys, &program, &args, out),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            let _ = writeln!(out, "error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;
    use std::process::ExitCode;

    const LS_FILES: &str = "git ls-files --cached --others --exclude-standard";

    const TABLE_PATH: &str = "docs/testing/coverage-exclusions.md";

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn package_errors_exit_with_failure() {
        let mut out = Vec::new();
        let code = run(
            &["package".to_owned()],
            &mut FakeSystem::default(),
            &mut out,
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(String::from_utf8(out).unwrap().starts_with("error: "));
    }

    #[test]
    fn run_dispatches_cross_setup() {
        let mut out = Vec::new();
        let code = run(
            &args(&["cross-setup"]),
            &mut FakeSystem::default(),
            &mut out,
        );
        assert_eq!(code, ExitCode::FAILURE);
        // Which reason depends on the system that runs this test.
        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("[FAILED] cross-setup: ")
        );
    }

    #[test]
    fn run_dispatches_windows_and_macos() {
        let linux = tools::HostOs::current().unwrap() == tools::HostOs::Linux;
        for (command, reason) in [
            ("windows", "cross: the Windows SDK is missing"),
            ("macos", "ffmpeg: cannot read xtask/ffmpeg.toml"),
        ] {
            let mut out = Vec::new();
            let code = run(&args(&[command]), &mut FakeSystem::default(), &mut out);
            assert_eq!(code, ExitCode::FAILURE);
            // One line, because one of the two never runs on a system.
            let expected = ["cross: runs on Linux only", reason][usize::from(linux)];
            let printed = String::from_utf8(out).unwrap();
            assert!(
                printed.starts_with(&format!("[FAILED] {expected}")),
                "{printed}"
            );
        }
    }

    #[test]
    fn run_passes_the_accepted_licence_on() {
        use crate::cross::setup::tests::machine;
        let linux = tools::HostOs::current().unwrap() == tools::HostOs::Linux;
        for (options, accepted) in [
            (&["cross-setup"][..], false),
            (&["cross-setup", "--accept-microsoft-license"], true),
        ] {
            let mut sys = machine(&[]);
            let _ = run(&args(options), &mut sys, &mut Vec::new());
            // Without a closure: on other systems there is no command to call it with.
            let downloads = sys.commands.join("\n").contains("\ncargo xwin cache");
            assert_eq!(downloads, accepted && linux, "{options:?}");
        }
    }

    #[test]
    fn run_dispatches_perf() {
        let linux = tools::HostOs::current().unwrap() == tools::HostOs::Linux;
        let mut out = Vec::new();
        let code = run(&args(&["perf"]), &mut FakeSystem::default(), &mut out);
        assert_eq!(code, ExitCode::FAILURE);
        // One line, because one of the two never runs on a system.
        let expected = [
            "error: perf: runs on Linux only (V-26)",
            "[FAILED] ffmpeg: cannot read xtask/ffmpeg.toml",
        ][usize::from(linux)];
        let printed = String::from_utf8(out).unwrap();
        assert!(printed.starts_with(expected), "{printed}");
    }

    #[test]
    fn run_dispatches_ffmpeg_build() {
        let mut out = Vec::new();
        let code = run(
            &args(&["ffmpeg", "build"]),
            &mut FakeSystem::default(),
            &mut out,
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("[FAILED] ffmpeg: cannot read xtask/ffmpeg.toml")
        );
    }

    #[test]
    fn run_dispatches_ffmpeg_env() {
        let os = tools::HostOs::current().unwrap();
        let mut sys = FakeSystem::default();
        let expected = ffmpeg::env::render(os, &ffmpeg::env::environment(os, &sys));
        let mut out = Vec::new();
        let code = run(&args(&["ffmpeg", "env"]), &mut sys, &mut out);
        assert_eq!(code, ExitCode::SUCCESS);
        let printed = String::from_utf8(out).unwrap();
        assert_eq!(printed, expected);
        assert!(printed.contains("FFMPEG_DIR"));
    }

    #[test]
    fn run_dispatches_release_check() {
        let mut out = Vec::new();
        let code = run(
            &args(&["release-check", "--tag", "v0.0.0-nope"]),
            &mut FakeSystem::default(),
            &mut out,
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(String::from_utf8(out).unwrap().starts_with("[FAILED] tag"));
    }

    #[test]
    fn run_dispatches_the_test_runner() {
        let mut sys = FakeSystem::default().with_run("t --quiet", false, 0);
        let mut out = Vec::new();
        let code = run(&args(&["test-runner", "t", "--quiet"]), &mut sys, &mut out);
        assert_eq!(code, ExitCode::FAILURE);
        assert!(String::from_utf8(out).unwrap().contains("exit status: 101"));
        assert_eq!(
            sys.commands,
            ["[env] RUSTC_BOOTSTRAP=1", "[here] t --quiet"]
        );
    }

    #[test]
    fn run_dispatches_sign_windows() {
        let mut out = Vec::new();
        let code = run(
            &args(&["sign-windows", "koma.exe"]),
            &mut FakeSystem::default(),
            &mut out,
        );
        assert_eq!(code, ExitCode::SUCCESS);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("[skipped] signing koma.exe")
        );
    }

    #[test]
    fn run_maps_usage_error_to_exit_2() {
        let mut out = Vec::new();
        let code = run(&args(&["bogus"]), &mut FakeSystem::default(), &mut out);
        assert_eq!(code, ExitCode::from(2));
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("usage: cargo xtask")
        );
    }

    #[test]
    fn run_returns_success_for_passing_check() {
        let mut sys = FakeSystem::default()
            .with_file(
                TABLE_PATH,
                "| Path | Reason | Added |\n|---|---|---|\n| `a.rs` | wiring | 2026-12-03 |\n",
            )
            .with_capture(LS_FILES, "a.rs\n");
        let code = run(&args(&["check-exclusions"]), &mut sys, &mut Vec::new());
        assert_eq!(code, ExitCode::SUCCESS);
    }

    #[test]
    fn run_dispatches_ci() {
        let mut out = Vec::new();
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_unstartable("cargo fmt --all --check");
        let code = run(&args(&["ci"]), &mut sys, &mut out);
        assert_eq!(code, ExitCode::FAILURE);
        assert_eq!(sys.commands.last().unwrap(), "cargo fmt --all --check");
    }

    #[test]
    fn run_dispatches_check_features() {
        let mut out = Vec::new();
        let code = run(
            &args(&["check-features"]),
            &mut FakeSystem::default(),
            &mut out,
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("error: cannot read Cargo.lock")
        );
    }

    #[test]
    fn run_dispatches_check_identity() {
        let mut out = Vec::new();
        let code = run(
            &args(&["check-identity"]),
            &mut FakeSystem::default(),
            &mut out,
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("error: cannot read crates/koma-app/Cargo.toml")
        );
    }

    #[test]
    fn run_dispatches_lint_tokens() {
        let mut sys = FakeSystem::default().with_capture(LS_FILES, "README.md\n");
        assert_eq!(
            run(&args(&["lint-tokens"]), &mut sys, &mut Vec::new()),
            ExitCode::SUCCESS
        );
    }

    #[test]
    fn run_dispatches_check_os_files() {
        let mut sys = FakeSystem::default().with_capture(LS_FILES, "x/linux.rs\n");
        let mut out = Vec::new();
        let code = run(&args(&["check-os-files"]), &mut sys, &mut out);
        assert_eq!(code, ExitCode::FAILURE);
        assert!(String::from_utf8(out).unwrap().starts_with("x/linux.rs: "));
    }

    #[test]
    fn run_dispatches_check_docs() {
        let mut sys = FakeSystem::default().with_capture(LS_FILES, "a.rs\n");
        assert_eq!(
            run(&args(&["check-docs"]), &mut sys, &mut Vec::new()),
            ExitCode::SUCCESS
        );
    }

    #[test]
    fn run_dispatches_ci_with_no_mutants() {
        use crate::gates::tests::{RUST_DIFF, passing_system};
        let mut sys = passing_system(RUST_DIFF);
        let mut out = Vec::new();
        let code = run(&args(&["ci", "--no-mutants"]), &mut sys, &mut out);
        assert_eq!(code, ExitCode::SUCCESS);
        assert_eq!(
            sys.commands.last().map(String::as_str),
            Some("cargo test --workspace --doc --locked")
        );
        assert!(
            String::from_utf8(out)
                .unwrap()
                .ends_with("[ok] doc tests (0.0 s)\n")
        );
    }

    #[test]
    fn run_passes_the_shard_on() {
        use crate::gates::tests::{RUST_DIFF, passing_system};
        // The files left out depend on the system that runs this test; the tests of `gates` pin the whole command.
        let os = tools::HostOs::current().unwrap();
        let exclusions = exclusions::load(&passing_system(RUST_DIFF)).unwrap();
        let expected = |in_place| {
            let diff = Some(gates::DIFF_PATH);
            let args = gates::mutants_args(os, diff, Some("1/2"), in_place, &exclusions);
            format!("cargo {}", args.join(" "))
        };
        for command in ["ci", "mutants"] {
            let mut sys = passing_system(RUST_DIFF);
            let code = run(
                &args(&[command, "--shard", "1/2"]),
                &mut sys,
                &mut Vec::new(),
            );
            assert_eq!(code, ExitCode::SUCCESS, "{command}");
            assert_eq!(sys.commands.last(), Some(&expected(false)), "{command}");

            let mut sys = passing_system(RUST_DIFF);
            let code = run(
                &args(&[command, "--in-place", "--shard", "1/2"]),
                &mut sys,
                &mut Vec::new(),
            );
            assert_eq!(code, ExitCode::SUCCESS, "{command}");
            assert_eq!(sys.commands.last(), Some(&expected(true)), "{command}");
        }

        let mut sys = passing_system(RUST_DIFF);
        let code = run(
            &args(&["mutants-full", "--shard", "1/2"]),
            &mut sys,
            &mut Vec::new(),
        );
        assert_eq!(code, ExitCode::SUCCESS);
        let full = gates::mutants_args(os, None, Some("1/2"), false, &exclusions);
        assert_eq!(
            sys.commands.last(),
            Some(&format!("cargo {}", full.join(" ")))
        );
    }

    #[test]
    fn run_dispatches_mutants() {
        let mut out = Vec::new();
        let code = run(
            &args(&["mutants", "--shard", "1/2"]),
            &mut FakeSystem::default().with_ffmpeg_build(),
            &mut out,
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("error: cannot read docs/testing/coverage-exclusions.md")
        );
    }

    #[test]
    fn run_dispatches_mutants_full() {
        let mut out = Vec::new();
        let code = run(
            &args(&["mutants-full"]),
            &mut FakeSystem::default().with_ffmpeg_build(),
            &mut out,
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("error: cannot read docs/testing/coverage-exclusions.md")
        );
    }

    #[test]
    fn run_returns_failure_for_failing_check() {
        let mut sys = FakeSystem::default()
            .with_file(
                TABLE_PATH,
                "| Path | Reason | Added |\n|---|---|---|\n| `gone.rs` | wiring | 2026-12-03 |\n",
            )
            .with_capture(LS_FILES, "a.rs\n");
        let code = run(&args(&["check-exclusions"]), &mut sys, &mut Vec::new());
        assert_eq!(code, ExitCode::FAILURE);
    }

    #[test]
    fn run_reports_errors_and_fails() {
        let mut out = Vec::new();
        let code = run(
            &args(&["check-exclusions"]),
            &mut FakeSystem::default(),
            &mut out,
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("error: cannot read docs/testing/coverage-exclusions.md")
        );
    }
}
