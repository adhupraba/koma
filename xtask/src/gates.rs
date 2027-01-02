//! The `ci` gate: every check a commit must pass, in order, stopping at the first failure
//! ([testing strategy §2](../../docs/testing/strategy.md)).

use crate::exclusions::{self, Exclusion, coverage_regex};
use crate::ffmpeg::env;
use crate::system::{System, remove_dir_if_present, stdout_of};
use crate::tools::HostOs;
use crate::{docs, features, identity, os_files, runner, tokens};
use anyhow::Context;
use regex::Regex;
use runner::TEST_ARGS;
use std::io::{self, Write};
use std::sync::LazyLock;
use std::time::Duration;

/// The longest a mutation run on a diff may take; a longer run means the change is too big.
pub const MUTATION_BUDGET: Duration = Duration::from_mins(15);

/// Where cargo-mutants writes its lists of mutants, one per line, by outcome.
const MUTANTS_OUT: &str = "mutants.out";

/// How cargo's line starts when rustc rejects a crate. A mutant that did not build without it was never compiled.
/// The log also holds the mutation's diff, whose lines start with a space, `+` or `-`, so they never match.
const COMPILE_ERROR: &str = "error: could not compile";

/// A terminal colour code; CI sets `CARGO_TERM_COLOR=always`, so cargo's lines in the logs start with them.
#[allow(clippy::expect_used)] // invariant: constant pattern
static COLOUR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("\u{1b}\\[[0-9;]*m").expect("invariant: constant pattern"));

/// The log of each unviable mutant in cargo-mutants' `outcomes.json` (27.1.0 writes `summary` before `log_path`).
#[allow(clippy::expect_used)] // invariant: constant pattern
static UNVIABLE_LOG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""summary":\s*"Unviable",\s*"log_path":\s*"([^"]+)""#)
        .expect("invariant: constant pattern")
});

/// How the linker's failure starts in a mutant's log. rustc reports it as an error too, but it says nothing about
/// the mutant.
const LINK_ERROR: &str = "error: linking with ";

/// The log of each caught mutant in cargo-mutants' `outcomes.json`.
#[allow(clippy::expect_used)] // invariant: constant pattern
static CAUGHT_LOG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""summary":\s*"CaughtMutant",\s*"log_path":\s*"([^"]+)""#)
        .expect("invariant: constant pattern")
});

/// Where the diff for `cargo mutants --in-diff` is written.
pub const DIFF_PATH: &str = "target/xtask/mutants.diff";

/// The arguments of the clippy gate, which the checks for other systems run too.
pub(crate) const CLIPPY_ARGS: &[&str] = &[
    "clippy",
    "--workspace",
    "--all-targets",
    "--locked",
    "--",
    "-D",
    "warnings",
];

/// The arguments of the doc test gate.
pub(crate) const DOC_TEST_ARGS: &[&str] = &["test", "--workspace", "--doc", "--locked"];

type Check = fn(&mut dyn System, &mut dyn Write) -> anyhow::Result<bool>;

enum Gate {
    Check(Check),
    Cargo(Vec<String>),
    Exclusions,
    Coverage,
    Mutants,
}

/// How a gate ended.
pub(crate) enum Verdict {
    Passed(Option<Duration>),
    Failed(Option<String>),
    Skipped(&'static str),
}

/// Runs every gate in order and stops at the first failure; the mutation gate tests only `shard` when given, and
/// is left out when `no_mutants` is set (the arm64 CI jobs).
///
/// # Errors
/// Fails when a tool cannot be started, git fails, or a file cannot be read or written.
pub fn ci(
    os: HostOs,
    sys: &mut dyn System,
    out: &mut dyn Write,
    base: &str,
    shard: Option<&str>,
    in_place: bool,
    no_mutants: bool,
) -> anyhow::Result<bool> {
    if !prepare(os, sys, out) {
        return Ok(false);
    }
    let mut exclusions = Vec::new();
    let mut gates = vec![
        ("fmt", Gate::Cargo(strings(&["fmt", "--all", "--check"]))),
        ("clippy", Gate::Cargo(strings(CLIPPY_ARGS))),
        ("check-exclusions", Gate::Exclusions),
        ("lint-tokens", Gate::Check(tokens::check)),
        ("check-docs", Gate::Check(docs::check)),
        ("check-identity", Gate::Check(identity::check)),
        ("check-features", Gate::Check(features::check)),
        ("check-os-files", Gate::Check(os_files::check)),
        ("deny", Gate::Cargo(strings(&["deny", "check"]))),
        ("coverage", Gate::Coverage),
        ("doc tests", Gate::Cargo(strings(DOC_TEST_ARGS))),
    ];
    if !no_mutants {
        // Stays last: in CI it leaves the last mutant's build in the shared target folder (docs/testing/strategy.md).
        gates.push(("mutants", Gate::Mutants));
    }
    for (name, gate) in gates {
        let verdict = match gate {
            Gate::Cargo(args) => cargo(sys, &args)?,
            Gate::Check(check) => passed_if(check(sys, out)?, None),
            Gate::Exclusions => match exclusions::check(sys, out)? {
                Some(checked) => {
                    exclusions = checked;
                    Verdict::Passed(None)
                }
                None => Verdict::Failed(None),
            },
            Gate::Coverage => cargo(sys, &coverage_args(&exclusions))?,
            Gate::Mutants => host_mutants(os, sys, base, shard, in_place, &exclusions)?,
        };
        if !report(out, name, &verdict) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Runs only the mutation gate of [`ci`] on the diff against `base`, limited to `shard` when given; CI runs the
/// second shard in a job of its own (ADR-0050).
///
/// # Errors
/// Fails when the exclusion table cannot be loaded, git fails, or `cargo mutants` cannot be started.
pub fn mutants(
    os: HostOs,
    sys: &mut dyn System,
    out: &mut dyn Write,
    base: &str,
    shard: Option<&str>,
    in_place: bool,
) -> anyhow::Result<bool> {
    if !prepare(os, sys, out) {
        return Ok(false);
    }
    let exclusions = exclusions::load(sys)?;
    let verdict = host_mutants(os, sys, base, shard, in_place, &exclusions)?;
    Ok(report(out, "mutants", &verdict))
}

/// Runs mutation testing on the whole workspace, or only on `shard` of it, without the time budget; the weekly
/// schedule runs six shards in jobs of their own (ADR-0067).
///
/// # Errors
/// Fails when the exclusion table cannot be loaded or `cargo mutants` cannot be started.
pub fn mutants_full(
    os: HostOs,
    sys: &mut dyn System,
    out: &mut dyn Write,
    shard: Option<&str>,
) -> anyhow::Result<bool> {
    if !prepare(os, sys, out) {
        return Ok(false);
    }
    let exclusions = exclusions::load(sys)?;
    runner::install(os, sys)?;
    let verdict = run_mutants(sys, &mutants_args(os, None, shard, false, &exclusions))?;
    Ok(report(out, "mutants", &verdict))
}

/// Checks the FFmpeg build and gives every child process its environment; says whether the gates may run.
pub(crate) fn prepare(os: HostOs, sys: &mut dyn System, out: &mut dyn Write) -> bool {
    if let Err(reason) = env::ready(sys) {
        let _ = writeln!(out, "[FAILED] ffmpeg: {reason}");
        return false;
    }
    for (key, value) in env::environment(os, sys) {
        sys.set_child_env(&key, &value);
    }
    true
}

/// Arguments for `cargo llvm-cov`: 100 % lines and regions of every file not excluded.
#[must_use]
pub fn coverage_args(exclusions: &[Exclusion]) -> Vec<String> {
    let mut args = strings(&[
        "llvm-cov",
        "--workspace",
        "--all-targets",
        "--locked",
        "--fail-under-lines",
        "100",
        "--fail-under-regions",
        "100",
    ]);
    if let Some(regex) = coverage_regex(exclusions) {
        args.extend(["--ignore-filename-regex".to_owned(), regex]);
    }
    args
}

/// Arguments for `cargo mutants`, limited to the diff in `diff_path` and to `shard` when given.
///
/// Shards take every n-th mutant, so the slow mutants of one crate spread over all of them. The arguments end with
/// those of the test binaries, which cargo-mutants passes on to `cargo test`.
#[must_use]
pub fn mutants_args(
    os: HostOs,
    diff_path: Option<&str>,
    shard: Option<&str>,
    in_place: bool,
    exclusions: &[Exclusion],
) -> Vec<String> {
    // Pinned, so neither the environment nor a config moves the output the gate reads.
    let mut args = strings(&["mutants", "--workspace", "--output", "."]);
    if in_place {
        args.push("--in-place".to_owned());
    }
    if let Some(path) = diff_path {
        args.extend(["--in-diff".to_owned(), path.to_owned()]);
    }
    if let Some(shard) = shard {
        args.extend(strings(&["--shard", shard, "--sharding", "round-robin"]));
    }
    for exclusion in exclusions {
        args.extend(["--exclude".to_owned(), exclusion.glob.clone()]);
    }
    for file in os_files::of_other_systems(os) {
        args.extend(["--exclude".to_owned(), file]);
    }
    // The first "--" ends cargo-mutants' options, the second ends cargo test's.
    args.extend(strings(&["--", "--"]));
    args.extend(strings(TEST_ARGS));
    args
}

/// Whether a unified diff changes any Rust source file.
#[must_use]
pub fn touches_rust(diff: &str) -> bool {
    diff.lines()
        .any(|line| line.starts_with("diff --git ") && is_rust_file(line))
}

/// Accepts a mutation run that took at most [`MUTATION_BUDGET`].
///
/// # Errors
/// Explains how far over the budget the run was.
pub fn check_budget(elapsed: Duration) -> Result<(), String> {
    if elapsed > MUTATION_BUDGET {
        return Err(format!(
            "took {:.1} s, over the {} s budget; split the change",
            elapsed.as_secs_f64(),
            MUTATION_BUDGET.as_secs()
        ));
    }
    Ok(())
}

/// The mutation gate of this system on the diff against `base`.
fn host_mutants(
    os: HostOs,
    sys: &mut dyn System,
    base: &str,
    shard: Option<&str>,
    in_place: bool,
    exclusions: &[Exclusion],
) -> anyhow::Result<Verdict> {
    mutants_on_diff(sys, base, |sys| {
        runner::install(os, sys)?;
        // CI runs in place in a throwaway checkout on a throwaway disk, so it keeps its settings.
        if !in_place {
            write_less(sys);
        }
        Ok(mutants_args(
            os,
            Some(DIFF_PATH),
            shard,
            in_place,
            exclusions,
        ))
    })
}

/// Makes the builds of a local mutation run write less to the disk: no debug information (ADR-0078).
pub(crate) fn write_less(sys: &mut dyn System) {
    sys.set_child_env("CARGO_PROFILE_DEV_DEBUG", "0");
}

/// Tests the mutants of the diff against `base` within [`MUTATION_BUDGET`]. `arguments` sets up the test runner and
/// gives the arguments of cargo-mutants; it is called only when there is something to test.
pub(crate) fn mutants_on_diff(
    sys: &mut dyn System,
    base: &str,
    arguments: impl FnOnce(&mut dyn System) -> anyhow::Result<Vec<String>>,
) -> anyhow::Result<Verdict> {
    let untracked: Vec<String> =
        stdout_of(sys, "git", &["ls-files", "--others", "--exclude-standard"])?
            .lines()
            .filter(|path| is_rust_file(path))
            .map(str::to_owned)
            .collect();
    if !untracked.is_empty() {
        return Ok(Verdict::Failed(Some(format!(
            "untracked Rust files: {}; stage them (git add) so mutation testing sees them",
            untracked.join(", ")
        ))));
    }
    let diff = stdout_of(
        sys,
        "git",
        // Fixed prefixes and unquoted paths whatever the user's git config, or cargo-mutants finds no files.
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--merge-base",
            base,
            "--no-color",
            "--no-ext-diff",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ],
    )?;
    if !touches_rust(&diff) {
        return Ok(Verdict::Skipped("no Rust changes"));
    }
    sys.write(DIFF_PATH, &diff)
        .with_context(|| format!("cannot write {DIFF_PATH}"))?;
    let args = arguments(sys)?;
    Ok(match run_mutants(sys, &args)? {
        Verdict::Passed(Some(elapsed)) => match check_budget(elapsed) {
            Ok(()) => Verdict::Passed(Some(elapsed)),
            Err(problem) => Verdict::Failed(Some(problem)),
        },
        other => other,
    })
}

/// The logs of the mutants that cargo-mutants found unviable, from its `outcomes.json`.
#[must_use]
pub fn unviable_logs(outcomes: &str) -> Vec<&str> {
    logs_matching(&UNVIABLE_LOG, outcomes)
}

/// The logs of the mutants that cargo-mutants counts as caught, from its `outcomes.json`.
#[must_use]
pub fn caught_logs(outcomes: &str) -> Vec<&str> {
    logs_matching(&CAUGHT_LOG, outcomes)
}

fn logs_matching<'a>(pattern: &Regex, outcomes: &'a str) -> Vec<&'a str> {
    pattern
        .captures_iter(outcomes)
        .filter_map(|found| found.get(1))
        .map(|log| log.as_str())
        .collect()
}

/// Runs cargo-mutants without the output of an earlier run, then checks in its logs that every mutant that did not
/// build was rejected by rustc (ADR-0043) and that every caught one made a test fail (ADR-0054).
///
/// Settings that break every build, such as a cargo argument that a crate refuses, make cargo-mutants count each
/// mutant as unviable; a test binary that cannot run makes it count each one as caught. Either way the run would pass
/// without testing anything.
fn run_mutants(sys: &mut dyn System, args: &[String]) -> anyhow::Result<Verdict> {
    remove_dir_if_present(sys, MUTANTS_OUT)
        .with_context(|| format!("cannot remove {MUTANTS_OUT}"))?;
    let verdict = cargo(sys, args)?;
    if !matches!(verdict, Verdict::Passed(_)) {
        return Ok(verdict);
    }
    // cargo-mutants writes nothing when the diff leaves no mutant to test.
    let Some(outcomes) = read_if_present(sys, &format!("{MUTANTS_OUT}/outcomes.json"))? else {
        return Ok(verdict);
    };
    for (path, log) in read_logs(sys, "unviable", &unviable_logs(&outcomes))? {
        let has = |start: &str| log.lines().any(|line| line.starts_with(start));
        if has(LINK_ERROR) {
            return Ok(Verdict::Failed(Some(format!(
                "a mutant did not link ({path}); check the build tools and the disk"
            ))));
        }
        if !has(COMPILE_ERROR) {
            return Ok(Verdict::Failed(Some(format!(
                "a mutant did not build, but rustc did not reject it ({path}); check the cargo-mutants settings"
            ))));
        }
    }
    for (path, log) in read_logs(sys, "caught", &caught_logs(&outcomes))? {
        if !log.lines().any(runner::shows_failure) {
            return Ok(Verdict::Failed(Some(format!(
                "a mutant counts as caught, but no test failed ({path}); check the test runner"
            ))));
        }
    }
    Ok(verdict)
}

/// The path and the text, without colour codes, of each of `logs`, the logs of the mutants of one outcome; there must
/// be one for every mutant in cargo-mutants' list of that outcome.
fn read_logs(
    sys: &dyn System,
    outcome: &str,
    logs: &[&str],
) -> anyhow::Result<Vec<(String, String)>> {
    let listed = read_if_present(sys, &format!("{MUTANTS_OUT}/{outcome}.txt"))?.unwrap_or_default();
    if logs.len() != listed.lines().count() {
        anyhow::bail!(
            "cannot find the log of every {outcome} mutant in {MUTANTS_OUT}/outcomes.json"
        );
    }
    logs.iter()
        .map(|log| {
            let path = format!("{MUTANTS_OUT}/{log}");
            // A test may print any bytes, and they end up in the log.
            let bytes = sys
                .read_bytes(&path)
                .with_context(|| format!("cannot read {path}"))?;
            let text = String::from_utf8_lossy(&bytes);
            let plain = COLOUR.replace_all(&text, "").into_owned();
            Ok((path, plain))
        })
        .collect()
}

/// The contents of `path`, or `None` when there is no such file.
fn read_if_present(sys: &dyn System, path: &str) -> anyhow::Result<Option<String>> {
    match sys.read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot read {path}")),
    }
}

pub(crate) fn cargo(sys: &mut dyn System, args: &[String]) -> anyhow::Result<Verdict> {
    run_gate(sys, "cargo", args)
}

/// Runs a gate that is one command.
pub(crate) fn run_gate(
    sys: &mut dyn System,
    program: &str,
    args: &[String],
) -> anyhow::Result<Verdict> {
    let outcome = sys
        .run(program, args)
        .with_context(|| format!("cannot start `{program} {}`", args.join(" ")))?;
    Ok(passed_if(outcome.success, Some(outcome.elapsed)))
}

fn passed_if(success: bool, elapsed: Option<Duration>) -> Verdict {
    if success {
        Verdict::Passed(elapsed)
    } else {
        Verdict::Failed(None)
    }
}

/// Writes one line for the gate and says whether it let the run continue.
pub(crate) fn report(out: &mut dyn Write, name: &str, verdict: &Verdict) -> bool {
    let (line, passed) = match verdict {
        Verdict::Passed(Some(elapsed)) => (
            format!("[ok] {name} ({:.1} s)", elapsed.as_secs_f64()),
            true,
        ),
        Verdict::Passed(None) => (format!("[ok] {name}"), true),
        Verdict::Failed(None) => (format!("[FAILED] {name}"), false),
        Verdict::Failed(Some(reason)) => (format!("[FAILED] {name}: {reason}"), false),
        Verdict::Skipped(reason) => (format!("[skipped] {name}: {reason}"), true),
    };
    let _ = writeln!(out, "{line}");
    passed
}

/// Rust sources end in `.rs` exactly; rustc does not accept other cases.
fn is_rust_file(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|extension| extension == "rs")
}

pub(crate) fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;
    use crate::ffmpeg::recipe::STAMP;

    const TABLE: &str =
        "| Path | Reason | Added |\n|---|---|---|\n| `a.rs` | wiring | 2026-12-03 |\n";
    const LS_FILES: &str = "git ls-files --cached --others --exclude-standard";
    const UNTRACKED: &str = "git ls-files --others --exclude-standard";
    const DIFF: &str = "git -c core.quotePath=false diff --merge-base HEAD --no-color --no-ext-diff --src-prefix=a/ --dst-prefix=b/";
    pub(crate) const RUST_DIFF: &str = "diff --git a/crates/koma-player/src/player.rs b/crates/koma-player/src/player.rs\n+// change\n";
    const FLATPAK: &str = "packaging/flatpak/io.example.koma";
    const IDENTITY_MANIFEST: &str = "[package]\nauthors = [\"P\"]\n[package.metadata.packager]\nproductName = \"Koma\"\nidentifier = \"io.example.koma\"\npublisher = \"P\"\n[package.metadata.winresource]\nCompanyName = \"P\"\nProductName = \"Koma\"\n";
    const IDENTITY_METAINFO: &str =
        "<id>io.example.koma</id><name>Koma</name><developer id=\"x\"><name>P</name></developer>";
    const COVERAGE: &str = r"cargo llvm-cov --workspace --all-targets --locked --fail-under-lines 100 --fail-under-regions 100 --ignore-filename-regex (^|[/\\])(a\.rs)$";
    const MUTANTS: &str = "cargo mutants --workspace --output . --in-diff target/xtask/mutants.diff --exclude a.rs --exclude macos.rs --exclude windows.rs -- -- -Zunstable-options --fail-fast";
    const FULL: &str = "cargo mutants --workspace --output . --exclude a.rs --exclude macos.rs --exclude windows.rs -- -- -Zunstable-options --fail-fast";
    const EXE: &str = "/ws/target/debug/xtask";
    const RUSTC: &str = "rustc -vV";
    const INSTALL_RUNNER: [&str; 4] = [
        RUSTC,
        "[remove] target/xtask/runner",
        "[copy] /ws/target/debug/xtask target/xtask/runner/xtask",
        "[env] CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER=/ws/target/xtask/runner/xtask test-runner",
    ];

    fn exclusion(glob: &str) -> Exclusion {
        Exclusion {
            glob: glob.to_owned(),
            reason: "r".to_owned(),
        }
    }

    /// A system on which the test runner can be installed.
    fn runnable(sys: FakeSystem) -> FakeSystem {
        sys.with_file(EXE, "program")
            .with_capture(RUSTC, "host: x86_64-unknown-linux-gnu\n")
    }

    pub(crate) fn passing_system(diff: &str) -> FakeSystem {
        runnable(FakeSystem::default())
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_file(identity::MANIFEST, IDENTITY_MANIFEST)
            .with_file(features::LOCK, "[[package]]\nname = \"koma-features\"\n")
            .with_file(&format!("{FLATPAK}.yml"), "id: io.example.koma\n")
            .with_file(
                &format!("{FLATPAK}.desktop"),
                "Name=Koma\nIcon=io.example.koma\n",
            )
            .with_file(&format!("{FLATPAK}.metainfo.xml"), IDENTITY_METAINFO)
            .with_capture(LS_FILES, "a.rs\n")
            .with_capture(UNTRACKED, "")
            .with_capture(DIFF, diff)
    }

    fn output(out: Vec<u8>) -> String {
        String::from_utf8(out).unwrap()
    }

    /// Runs [`super::ci`] in the default copy mode, which is required on developer machines.
    fn ci(
        os: HostOs,
        sys: &mut dyn System,
        out: &mut dyn Write,
        base: &str,
        shard: Option<&str>,
    ) -> anyhow::Result<bool> {
        super::ci(os, sys, out, base, shard, false, false)
    }

    /// Runs [`super::mutants`] in the default copy mode, which is required on developer machines.
    fn mutants(
        os: HostOs,
        sys: &mut dyn System,
        out: &mut dyn Write,
        base: &str,
        shard: Option<&str>,
    ) -> anyhow::Result<bool> {
        super::mutants(os, sys, out, base, shard, false)
    }

    #[test]
    fn ci_runs_gates_in_order() {
        let mut sys = passing_system(RUST_DIFF);
        let mut out = Vec::new();
        assert!(ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(
            sys.commands,
            vec![
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib",
                "cargo fmt --all --check",
                "cargo clippy --workspace --all-targets --locked -- -D warnings",
                LS_FILES,
                LS_FILES,
                LS_FILES,
                LS_FILES,
                "cargo deny check",
                r"cargo llvm-cov --workspace --all-targets --locked --fail-under-lines 100 --fail-under-regions 100 --ignore-filename-regex (^|[/\\])(a\.rs)$",
                "cargo test --workspace --doc --locked",
                UNTRACKED,
                DIFF,
                INSTALL_RUNNER[0],
                INSTALL_RUNNER[1],
                INSTALL_RUNNER[2],
                INSTALL_RUNNER[3],
                LEAN,
                "[remove] mutants.out",
                MUTANTS,
            ]
        );
        assert_eq!(sys.read_to_string(DIFF_PATH).unwrap(), RUST_DIFF);
        assert_eq!(
            output(out),
            "[ok] fmt (0.0 s)\n[ok] clippy (0.0 s)\n[ok] check-exclusions\n[ok] lint-tokens\n[ok] check-docs\n[ok] check-identity\n\
             [ok] check-features\n[ok] check-os-files\n[ok] deny (0.0 s)\n[ok] coverage (0.0 s)\n[ok] doc tests (0.0 s)\n[ok] mutants (0.0 s)\n"
        );
    }

    #[test]
    fn ci_no_mutants_runs_every_gate_but_mutants() {
        let mut sys = passing_system(RUST_DIFF);
        let mut out = Vec::new();
        assert!(super::ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None, false, true).unwrap());
        assert_eq!(
            sys.commands,
            vec![
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib",
                "cargo fmt --all --check",
                "cargo clippy --workspace --all-targets --locked -- -D warnings",
                LS_FILES,
                LS_FILES,
                LS_FILES,
                LS_FILES,
                "cargo deny check",
                r"cargo llvm-cov --workspace --all-targets --locked --fail-under-lines 100 --fail-under-regions 100 --ignore-filename-regex (^|[/\\])(a\.rs)$",
                "cargo test --workspace --doc --locked",
            ]
        );
        assert_eq!(
            output(out),
            "[ok] fmt (0.0 s)\n[ok] clippy (0.0 s)\n[ok] check-exclusions\n[ok] lint-tokens\n[ok] check-docs\n[ok] check-identity\n\
             [ok] check-features\n[ok] check-os-files\n[ok] deny (0.0 s)\n[ok] coverage (0.0 s)\n[ok] doc tests (0.0 s)\n"
        );
    }

    #[test]
    fn ci_no_mutants_refuses_a_stale_ffmpeg_build() {
        let mut sys = passing_system(RUST_DIFF).with_file(STAMP, "stale");
        let mut out = Vec::new();
        assert!(!super::ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None, false, true).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] ffmpeg: not built for the current pins; run cargo xtask ffmpeg build\n"
        );
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn ci_no_mutants_stops_at_a_failing_gate() {
        let mut sys = passing_system(RUST_DIFF).with_run(
            "cargo clippy --workspace --all-targets --locked -- -D warnings",
            false,
            3,
        );
        let mut out = Vec::new();
        assert!(!super::ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None, false, true).unwrap());
        assert_eq!(sys.commands.len(), 4);
        assert_eq!(output(out), "[ok] fmt (0.0 s)\n[FAILED] clippy\n");
    }

    #[test]
    fn ci_runs_lint_tokens_after_exclusions() {
        let mut out = Vec::new();
        ci(
            HostOs::Linux,
            &mut passing_system(RUST_DIFF),
            &mut out,
            "HEAD",
            None,
        )
        .unwrap();
        assert!(output(out).contains("[ok] check-exclusions\n[ok] lint-tokens\n"));
    }

    #[test]
    fn failing_lint_tokens_stops_the_gate() {
        let mut sys = passing_system(RUST_DIFF)
            .with_capture(LS_FILES, "a.rs\nb.slint\n")
            .with_file("b.slint", "w: 4px;");
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with("[FAILED] lint-tokens\n"));
    }

    #[test]
    fn lint_tokens_error_is_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_capture(LS_FILES, "a.rs\nunreadable.slint\n");
        let error = ci(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot read unreadable.slint");
    }

    #[test]
    fn ci_runs_check_docs_after_lint_tokens() {
        let mut out = Vec::new();
        ci(
            HostOs::Linux,
            &mut passing_system(RUST_DIFF),
            &mut out,
            "HEAD",
            None,
        )
        .unwrap();
        assert!(output(out).contains("[ok] lint-tokens\n[ok] check-docs\n[ok] check-identity"));
    }

    #[test]
    fn ci_runs_check_identity_after_check_docs() {
        let mut out = Vec::new();
        ci(
            HostOs::Linux,
            &mut passing_system(RUST_DIFF),
            &mut out,
            "HEAD",
            None,
        )
        .unwrap();
        assert!(output(out).contains("[ok] check-docs\n[ok] check-identity\n[ok] check-features"));
    }

    #[test]
    fn a_stale_feature_entry_stops_the_gate() {
        let mut sys = passing_system(RUST_DIFF).with_file(
            features::LOCK,
            "[[package]]\nname = \"koma-features\"\ndependencies = [\"old\"]\n",
        );
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with("[FAILED] check-features\n"));
        assert!(!sys.commands.contains(&"cargo deny check".to_owned()));
    }

    #[test]
    fn failing_check_os_files_stops_the_gate() {
        let mut sys = passing_system(RUST_DIFF).with_capture(LS_FILES, "a.rs\nx/linux.rs\n");
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with("[FAILED] check-os-files\n"));
        assert!(!sys.commands.contains(&"cargo deny check".to_owned()));
    }

    #[test]
    fn failing_check_identity_stops_the_gate() {
        let mut sys = passing_system(RUST_DIFF)
            .with_file(&format!("{FLATPAK}.yml"), "id: io.example.other\n");
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with("[FAILED] check-identity\n"));
        assert!(!sys.commands.contains(&"cargo deny check".to_owned()));
    }

    #[test]
    fn failing_check_docs_stops_the_gate() {
        let mut sys = passing_system(RUST_DIFF).with_capture(LS_FILES, "a.rs\nx/Cargo.toml\n");
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with("x has no README.md\n[FAILED] check-docs\n"));
    }

    #[test]
    fn ci_stops_at_first_failing_gate() {
        let mut sys = passing_system(RUST_DIFF).with_run(
            "cargo clippy --workspace --all-targets --locked -- -D warnings",
            false,
            3,
        );
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(sys.commands.len(), 4);
        assert_eq!(output(out), "[ok] fmt (0.0 s)\n[FAILED] clippy\n");
    }

    #[test]
    fn failing_check_stops_the_gate() {
        let mut sys = passing_system(RUST_DIFF).with_capture(LS_FILES, "b.rs\n");
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with("a.rs matches no file\n[FAILED] check-exclusions\n"));
        assert_eq!(sys.commands.len(), 5);
    }

    #[test]
    fn gate_that_cannot_start_is_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_unstartable("cargo fmt --all --check");
        let error = ci(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot start `cargo fmt --all --check`");
    }

    #[test]
    fn check_error_stops_the_gate() {
        let mut sys =
            passing_system(RUST_DIFF).with_failed_capture(LS_FILES, "not a git repository");
        let error = ci(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert!(error.to_string().contains("not a git repository"));
    }

    #[test]
    fn coverage_that_cannot_start_is_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_unstartable(COVERAGE);
        assert!(ci(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).is_err());
    }

    #[test]
    fn untracked_listing_failure_is_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_failed_capture(UNTRACKED, "broken index");
        let error = ci(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert!(error.to_string().contains("broken index"));
    }

    #[test]
    fn mutants_that_cannot_start_are_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_unstartable(MUTANTS);
        assert!(ci(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).is_err());
    }

    #[test]
    fn elapsed_time_is_reported_in_seconds() {
        let mut sys = passing_system(RUST_DIFF).with_run("cargo fmt --all --check", true, 90);
        let mut out = Vec::new();
        ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap();
        assert!(output(out).starts_with("[ok] fmt (90.0 s)\n"));
    }

    #[test]
    fn coverage_args_omit_regex_without_exclusions() {
        assert!(!coverage_args(&[]).contains(&"--ignore-filename-regex".to_owned()));
        assert_eq!(coverage_args(&[]).len(), 8);
    }

    #[test]
    fn coverage_args_include_regex() {
        let args = coverage_args(&[exclusion("a.rs")]);
        assert_eq!(
            &args[8..],
            [
                r"--ignore-filename-regex".to_owned(),
                r"(^|[/\\])(a\.rs)$".to_owned()
            ]
        );
    }

    #[test]
    fn touches_rust_detects_rs_files() {
        assert!(touches_rust("diff --git a/x/y.rs b/x/y.rs\n"));
        assert!(!touches_rust(
            "diff --git a/docs/a.md b/docs/a.md\n+see x.rs\n"
        ));
        assert!(!touches_rust(""));
    }

    #[test]
    fn mutants_skipped_when_diff_has_no_rust() {
        let mut sys = passing_system("diff --git a/docs/a.md b/docs/a.md\n");
        let mut out = Vec::new();
        assert!(ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with("[skipped] mutants: no Rust changes\n"));
        assert!(!sys.commands.contains(&MUTANTS.to_owned()));
    }

    #[test]
    fn untracked_rust_files_fail_the_gate() {
        let mut sys =
            passing_system(RUST_DIFF).with_capture(UNTRACKED, "notes.txt\nxtask/src/new.rs\n");
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with(
            "[FAILED] mutants: untracked Rust files: xtask/src/new.rs; stage them (git add) so mutation testing sees them\n"
        ));
        assert!(!sys.commands.contains(&DIFF.to_owned()));
    }

    #[test]
    fn unknown_base_fails_naming_the_rev() {
        let mut sys = passing_system(RUST_DIFF).with_failed_capture(
            "git -c core.quotePath=false diff --merge-base origin/main --no-color --no-ext-diff --src-prefix=a/ --dst-prefix=b/",
            "fatal: bad revision",
        );
        let error = ci(
            HostOs::Linux,
            &mut sys,
            &mut Vec::new(),
            "origin/main",
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("origin/main"));
    }

    #[test]
    fn unwritable_diff_file_is_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_unwritable(DIFF_PATH);
        let error = ci(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot write target/xtask/mutants.diff");
    }

    #[test]
    fn missed_mutants_fail_the_gate() {
        let mut sys = passing_system(RUST_DIFF).with_run(MUTANTS, false, 5);
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with("[FAILED] mutants\n"));
    }

    #[test]
    fn mutation_budget_exceeded_fails() {
        let mut sys = passing_system(RUST_DIFF).with_run(MUTANTS, true, 901);
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with(
            "[FAILED] mutants: took 901.0 s, over the 900 s budget; split the change\n"
        ));
    }

    #[test]
    fn budget_at_limit_passes() {
        assert_eq!(check_budget(MUTATION_BUDGET), Ok(()));
        assert!(check_budget(MUTATION_BUDGET + Duration::from_millis(1)).is_err());
    }

    const SHARD: &str = "cargo mutants --workspace --output . --in-diff target/xtask/mutants.diff --shard 1/2 --sharding round-robin --exclude a.rs --exclude macos.rs --exclude windows.rs -- -- -Zunstable-options --fail-fast";
    const SHARD_IN_PLACE: &str = "cargo mutants --workspace --output . --in-place --in-diff target/xtask/mutants.diff --shard 1/2 --sharding round-robin --exclude a.rs --exclude macos.rs --exclude windows.rs -- -- -Zunstable-options --fail-fast";

    #[test]
    fn a_diff_of_several_crates_runs_cargo_mutants_once() {
        let diff = concat!(
            "diff --git a/crates/koma-subs/src/ttml.rs b/crates/koma-subs/src/ttml.rs\n",
            "+// change\n",
            "diff --git a/crates/koma-player/src/player.rs b/crates/koma-player/src/player.rs\n",
            "+// change\n",
        );
        let mut sys = passing_system(diff).with_run(MUTANTS, true, 7);
        let mut out = Vec::new();
        assert!(mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        let runs: Vec<&String> = sys
            .commands
            .iter()
            .filter(|command| command.starts_with("cargo mutants"))
            .collect();
        assert_eq!(runs, [MUTANTS]);
        assert_eq!(output(out), "[ok] mutants (7.0 s)\n");
    }

    #[test]
    fn a_runner_that_cannot_be_installed_stops_the_mutation_gate() {
        let mut sys = passing_system(RUST_DIFF).with_unwritable(crate::runner::FOLDER);
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot remove target/xtask/runner");
        let mut sys = runnable(FakeSystem::default())
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_unwritable(crate::runner::FOLDER);
        assert!(mutants_full(HostOs::Linux, &mut sys, &mut Vec::new(), None).is_err());
    }

    #[test]
    fn files_of_other_systems_are_not_mutated() {
        for (os, excluded) in [
            (HostOs::Linux, ["macos.rs", "windows.rs"]),
            (HostOs::MacOs, ["linux.rs", "windows.rs"]),
            (HostOs::Windows, ["linux.rs", "macos.rs"]),
        ] {
            let args = mutants_args(os, None, None, false, &[]);
            let files: Vec<&String> = args
                .iter()
                .zip(args.iter().skip(1))
                .filter(|(option, _)| *option == "--exclude")
                .map(|(_, file)| file)
                .collect();
            assert_eq!(files, excluded, "{os:?}");
        }
    }

    #[test]
    fn ci_tests_only_the_shard_it_is_given() {
        let mut sys = passing_system(RUST_DIFF);
        assert!(
            ci(
                HostOs::Linux,
                &mut sys,
                &mut Vec::new(),
                "HEAD",
                Some("1/2")
            )
            .unwrap()
        );
        assert_eq!(sys.commands.last().unwrap(), SHARD);
    }

    #[test]
    fn ci_and_mutants_pass_in_place_only_when_asked() {
        let mut sys = passing_system(RUST_DIFF);
        assert!(
            super::ci(
                HostOs::Linux,
                &mut sys,
                &mut Vec::new(),
                "HEAD",
                Some("1/2"),
                true,
                false
            )
            .unwrap()
        );
        assert_eq!(sys.commands.last().unwrap(), SHARD_IN_PLACE);

        let mut sys = passing_system(RUST_DIFF);
        assert!(
            super::mutants(
                HostOs::Linux,
                &mut sys,
                &mut Vec::new(),
                "HEAD",
                Some("1/2"),
                true
            )
            .unwrap()
        );
        assert_eq!(sys.commands.last().unwrap(), SHARD_IN_PLACE);
    }

    #[test]
    fn local_mutants_write_less_and_in_place_runs_keep_their_environment() {
        for (in_place, expected) in [(false, &[LEAN][..]), (true, &[])] {
            let mut sys = passing_system(RUST_DIFF);
            assert!(
                super::mutants(
                    HostOs::Linux,
                    &mut sys,
                    &mut Vec::new(),
                    "HEAD",
                    None,
                    in_place
                )
                .unwrap()
            );
            let set: Vec<&str> = sys
                .commands
                .iter()
                .map(String::as_str)
                .filter(|command| {
                    command.starts_with("[env] CARGO_") && !command.contains("_RUNNER=")
                })
                .collect();
            assert_eq!(set, expected, "in place: {in_place}");
        }
    }

    const LEAN: &str = "[env] CARGO_PROFILE_DEV_DEBUG=0";

    #[test]
    fn mutants_runs_only_the_mutation_gate() {
        let mut sys = passing_system(RUST_DIFF);
        let mut out = Vec::new();
        assert!(mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", Some("1/2")).unwrap());
        assert_eq!(
            sys.commands,
            vec![
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib",
                UNTRACKED,
                DIFF,
                INSTALL_RUNNER[0],
                INSTALL_RUNNER[1],
                INSTALL_RUNNER[2],
                INSTALL_RUNNER[3],
                LEAN,
                "[remove] mutants.out",
                SHARD,
            ]
        );
        assert_eq!(sys.read_to_string(DIFF_PATH).unwrap(), RUST_DIFF);
        assert_eq!(output(out), "[ok] mutants (0.0 s)\n");
    }

    #[test]
    fn mutants_keeps_the_budget_for_each_shard() {
        let mut sys = passing_system(RUST_DIFF).with_run(SHARD, true, 901);
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", Some("1/2")).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] mutants: took 901.0 s, over the 900 s budget; split the change\n"
        );
    }

    #[test]
    fn mutants_skips_a_diff_without_rust() {
        let mut sys = passing_system("diff --git a/README.md b/README.md\n");
        let mut out = Vec::new();
        assert!(mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(output(out), "[skipped] mutants: no Rust changes\n");
    }

    #[test]
    fn mutants_that_cannot_start_are_an_error_alone_too() {
        let mut sys = passing_system(RUST_DIFF).with_unstartable(SHARD);
        assert!(
            mutants(
                HostOs::Linux,
                &mut sys,
                &mut Vec::new(),
                "HEAD",
                Some("1/2")
            )
            .is_err()
        );
    }

    #[test]
    fn mutants_without_the_exclusion_table_is_an_error() {
        let mut sys = FakeSystem::default().with_ffmpeg_build();
        assert!(mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).is_err());
    }

    #[test]
    fn mutants_refuses_a_stale_ffmpeg_build() {
        let mut sys = passing_system(RUST_DIFF).with_file(STAMP, "stale");
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] ffmpeg: not built for the current pins; run cargo xtask ffmpeg build\n"
        );
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn mutants_full_has_no_diff_and_no_budget() {
        let mut sys = runnable(FakeSystem::default())
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run(FULL, true, 3 * 3600);
        let mut out = Vec::new();
        assert!(mutants_full(HostOs::Linux, &mut sys, &mut out, None).unwrap());
        assert_eq!(
            sys.commands,
            vec![
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib",
                INSTALL_RUNNER[0],
                INSTALL_RUNNER[1],
                INSTALL_RUNNER[2],
                INSTALL_RUNNER[3],
                "[remove] mutants.out",
                FULL,
            ]
        );
        assert_eq!(output(out), "[ok] mutants (10800.0 s)\n");
    }

    #[test]
    fn mutants_full_tests_only_the_given_shard() {
        const SHARD: &str = "cargo mutants --workspace --output . --shard 1/6 --sharding round-robin --exclude a.rs --exclude macos.rs --exclude windows.rs -- -- -Zunstable-options --fail-fast";
        let mut sys = runnable(FakeSystem::default())
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run(SHARD, true, 3 * 3600);
        let mut out = Vec::new();
        assert!(mutants_full(HostOs::Linux, &mut sys, &mut out, Some("1/6")).unwrap());
        assert_eq!(sys.commands.last().map(String::as_str), Some(SHARD));
        assert_eq!(output(out), "[ok] mutants (10800.0 s)\n");
    }

    #[test]
    fn mutants_full_that_cannot_start_is_an_error() {
        let mut sys = runnable(FakeSystem::default())
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_unstartable(FULL);
        assert!(mutants_full(HostOs::Linux, &mut sys, &mut Vec::new(), None).is_err());
    }

    /// `outcomes.json` as cargo-mutants 27.1.0 writes it, with one caught mutant and these unviable ones.
    fn outcomes(unviable: &[&str]) -> String {
        let entry = |summary: &str, log: &str| {
            format!(
                "    {{\n      \"scenario\": {{}},\n      \"summary\": \"{summary}\",\n      \"log_path\": \"{log}\",\n      \"diff_path\": null\n    }}"
            )
        };
        let mut entries = vec![entry("CaughtMutant", "log/caught.log")];
        entries.extend(unviable.iter().map(|log| entry("Unviable", log)));
        format!("{{\n  \"outcomes\": [\n{}\n  ]\n}}\n", entries.join(",\n"))
    }

    const TEST_FAILED: &str = "running 2 tests\ntest result: FAILED. 1 passed; 1 failed\n";

    /// Adds the list and the log of the one caught mutant that `outcomes` names.
    fn with_caught(sys: FakeSystem, log: &str) -> FakeSystem {
        sys.with_file("mutants.out/caught.txt", "a: mutant\n")
            .with_file("mutants.out/log/caught.log", log)
    }

    /// A system whose cargo-mutants run left these unviable mutants, each with its log.
    fn with_unviable(sys: FakeSystem, logs: &[(&str, &str)]) -> FakeSystem {
        let names: Vec<&str> = logs.iter().map(|(name, _)| *name).collect();
        let listed = "a: mutant\n".repeat(names.len());
        let sys = with_caught(sys, TEST_FAILED)
            .with_file("mutants.out/outcomes.json", &outcomes(&names))
            .with_file("mutants.out/unviable.txt", &listed);
        logs.iter().fold(sys, |sys, (name, log)| {
            sys.with_file(&format!("mutants.out/{name}"), log)
        })
    }

    const REJECTED: &str =
        "error[E0277]: the trait bound is not satisfied\nerror: could not compile `a` (lib)\n";
    const REFUSED: &str = "error: no test target matches pattern `*` in `a@0.1.0` package\n";

    #[test]
    fn unviable_logs_are_read_from_the_outcomes() {
        let json = outcomes(&["log/a.log", "log/b.log"]);
        assert_eq!(unviable_logs(&json), ["log/a.log", "log/b.log"]);
        assert!(unviable_logs(&outcomes(&[])).is_empty());
    }

    #[test]
    fn mutants_that_rustc_rejects_are_normal() {
        let mut sys = with_unviable(
            passing_system(RUST_DIFF),
            &[("log/a.log", REJECTED), ("log/b.log", REJECTED)],
        );
        let mut out = Vec::new();
        assert!(mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(output(out), "[ok] mutants (0.0 s)\n");
    }

    #[test]
    fn a_mutant_that_never_reached_rustc_fails_the_run() {
        let mut sys = with_unviable(
            passing_system(RUST_DIFF),
            &[("log/a.log", REJECTED), ("log/b.log", REFUSED)],
        );
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", Some("1/2")).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] mutants: a mutant did not build, but rustc did not reject it (mutants.out/log/b.log); \
             check the cargo-mutants settings\n"
        );
    }

    #[test]
    fn a_coloured_compile_error_counts() {
        let coloured =
            "\u{1b}[1m\u{1b}[91merror\u{1b}[0m\u{1b}[1m: could not compile `a` (lib)\u{1b}[0m\n";
        let mut sys = with_unviable(passing_system(RUST_DIFF), &[("log/a.log", coloured)]);
        assert!(mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap());
    }

    #[test]
    fn the_words_in_the_mutation_diff_do_not_count() {
        let diff = "*** mutation diff:\n-    // could not compile\n+    error: could not compile\n";
        let mut sys = with_unviable(
            passing_system(RUST_DIFF),
            &[("log/a.log", &format!("{diff}{REFUSED}"))],
        );
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
    }

    #[test]
    fn outcomes_that_miss_an_unviable_mutant_are_an_error() {
        let mut sys = with_unviable(passing_system(RUST_DIFF), &[("log/a.log", REJECTED)])
            .with_file("mutants.out/unviable.txt", "a: mutant\nb: mutant\n");
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(
            error.to_string(),
            "cannot find the log of every unviable mutant in mutants.out/outcomes.json"
        );
    }

    #[test]
    fn outcomes_without_a_list_mean_no_unviable_mutant() {
        let mut sys = with_caught(passing_system(RUST_DIFF), TEST_FAILED)
            .with_file("mutants.out/outcomes.json", &outcomes(&[]));
        assert!(mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap());
    }

    /// A run that reports one caught mutant with this log.
    fn caught_with(log: &str) -> FakeSystem {
        with_caught(passing_system(RUST_DIFF), log)
            .with_file("mutants.out/outcomes.json", &outcomes(&[]))
    }

    fn gate_of(mut sys: FakeSystem) -> (bool, String) {
        let mut out = Vec::new();
        let passed = mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap();
        (passed, output(out))
    }

    #[test]
    fn caught_logs_are_read_from_the_outcomes() {
        assert_eq!(caught_logs(&outcomes(&["log/a.log"])), ["log/caught.log"]);
    }

    #[test]
    fn a_caught_mutant_needs_a_failed_test_in_its_log() {
        let abnormal = format!("running 1 test\n{} signal: 11\n", runner::ABNORMAL_EXIT);
        let coloured = "test result: \u{1b}[31mFAILED\u{1b}[m. 0 passed\n";
        for log in [TEST_FAILED, &abnormal, coloured] {
            assert!(gate_of(caught_with(log)).0, "{log}");
        }
    }

    #[test]
    fn a_mutant_caught_without_a_failed_test_fails_the_run() {
        // Cargo could not run the test binary: cargo-mutants counts that as caught.
        let log = "-test result: FAILED. (the mutation diff)\nerror: could not execute process\n";
        assert_eq!(
            gate_of(caught_with(log)),
            (
                false,
                "[FAILED] mutants: a mutant counts as caught, but no test failed (mutants.out/log/caught.log); \
                 check the test runner\n"
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_log_with_bytes_that_are_not_utf8_is_still_read() {
        let log = [
            b"\xff\xfe printed by a test\n".as_slice(),
            TEST_FAILED.as_bytes(),
        ]
        .concat();
        let sys = caught_with("").with_raw_file("mutants.out/log/caught.log", &log);
        assert!(gate_of(sys).0);
    }

    #[test]
    fn outcomes_that_miss_a_caught_mutant_are_an_error() {
        let mut sys =
            caught_with(TEST_FAILED).with_file("mutants.out/caught.txt", "a: mutant\nb: mutant\n");
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(
            error.to_string(),
            "cannot find the log of every caught mutant in mutants.out/outcomes.json"
        );
    }

    #[test]
    fn an_unreadable_caught_list_or_log_is_an_error() {
        for path in ["mutants.out/caught.txt", "mutants.out/log/caught.log"] {
            let mut sys = caught_with(TEST_FAILED).with_unreadable(path);
            let error =
                mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
            assert_eq!(error.to_string(), format!("cannot read {path}"));
        }
    }

    #[test]
    fn a_mutant_that_only_failed_to_link_fails_the_run() {
        let log = "error: linking with `cc` failed: exit status: 1\nerror: could not compile `a` (lib test)\n";
        let sys = with_unviable(passing_system(RUST_DIFF), &[("log/a.log", log)]);
        assert_eq!(
            gate_of(sys),
            (
                false,
                "[FAILED] mutants: a mutant did not link (mutants.out/log/a.log); check the build tools and the disk\n"
                    .to_owned()
            )
        );
    }

    #[test]
    fn the_output_of_an_earlier_run_is_removed_first() {
        let mut sys = passing_system(RUST_DIFF);
        assert!(mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap());
        let at = |command: &str| sys.commands.iter().position(|run| run == command).unwrap();
        assert!(at("[remove] mutants.out") < at(MUTANTS));
    }

    #[test]
    fn output_that_cannot_be_removed_is_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_unwritable("mutants.out");
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot remove mutants.out");
    }

    #[test]
    fn unreadable_outcomes_are_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_unreadable("mutants.out/outcomes.json");
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot read mutants.out/outcomes.json");
    }

    #[test]
    fn an_unreadable_list_is_an_error() {
        let mut sys = with_unviable(passing_system(RUST_DIFF), &[("log/a.log", REJECTED)])
            .with_unreadable("mutants.out/unviable.txt");
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot read mutants.out/unviable.txt");
    }

    #[test]
    fn an_unreadable_log_is_an_error() {
        let mut sys = with_unviable(passing_system(RUST_DIFF), &[("log/a.log", REJECTED)])
            .with_unreadable("mutants.out/log/a.log");
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot read mutants.out/log/a.log");
    }

    #[test]
    fn a_full_run_is_checked_too() {
        let sys = runnable(FakeSystem::default())
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run(FULL, true, 1);
        let mut sys = with_unviable(sys, &[("log/a.log", REFUSED)]);
        let mut out = Vec::new();
        assert!(!mutants_full(HostOs::Linux, &mut sys, &mut out, None).unwrap());
        assert!(output(out).starts_with("[FAILED] mutants: a mutant did not build"));
    }

    #[test]
    fn a_failed_run_is_not_inspected() {
        let mut sys = runnable(FakeSystem::default())
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run(FULL, false, 1)
            .with_unreadable("mutants.out/outcomes.json");
        let mut out = Vec::new();
        assert!(!mutants_full(HostOs::Linux, &mut sys, &mut out, None).unwrap());
        assert_eq!(output(out), "[FAILED] mutants\n");
    }

    #[test]
    fn mutants_full_reports_failure() {
        let mut sys = runnable(FakeSystem::default())
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run(FULL, false, 1);
        let mut out = Vec::new();
        assert!(!mutants_full(HostOs::Linux, &mut sys, &mut out, None).unwrap());
        assert_eq!(output(out), "[FAILED] mutants\n");
    }

    #[test]
    fn ci_refuses_a_stale_ffmpeg_build() {
        let mut sys = passing_system(RUST_DIFF).with_file(STAMP, "stale");
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] ffmpeg: not built for the current pins; run cargo xtask ffmpeg build\n"
        );
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn ci_passes_the_ffmpeg_environment_to_cargo() {
        let mut sys = passing_system(RUST_DIFF).with_env("LD_LIBRARY_PATH", "/old");
        ci(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap();
        assert_eq!(
            sys.commands[..3],
            [
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib:/old",
                "cargo fmt --all --check"
            ]
        );
    }

    #[test]
    fn mutants_full_refuses_a_stale_ffmpeg_build() {
        let mut sys = FakeSystem::default()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_ffmpeg_build()
            .with_file(STAMP, "stale");
        let mut out = Vec::new();
        assert!(!mutants_full(HostOs::Linux, &mut sys, &mut out, None).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] ffmpeg: not built for the current pins; run cargo xtask ffmpeg build\n"
        );
        assert!(sys.commands.is_empty());
    }
}
