//! The `ci` gate: every check a commit must pass, in order, stopping at the first failure
//! ([testing strategy §2](../../docs/testing/strategy.md)).

use crate::exclusions::{self, Exclusion, coverage_regex};
use crate::ffmpeg::env;
use crate::system::{System, remove_dir_if_present, stdout_of};
use crate::tools::HostOs;
use crate::{docs, identity, tokens};
use anyhow::Context;
use std::io::{self, Write};
use std::time::Duration;

/// The longest a mutation run on a diff may take; a longer run means the change is too big.
pub const MUTATION_BUDGET: Duration = Duration::from_mins(10);

/// Where cargo-mutants writes its lists of mutants, one per line, by outcome.
const MUTANTS_OUT: &str = "mutants.out";

/// Below this many unviable mutants a run is never suspect: a small diff may hold mostly unbuildable mutants.
const UNVIABLE_FLOOR: usize = 10;

/// Where the diff for `cargo mutants --in-diff` is written.
pub const DIFF_PATH: &str = "target/xtask/mutants.diff";

type Check = fn(&mut dyn System, &mut dyn Write) -> anyhow::Result<bool>;

enum Gate {
    Check(Check),
    Cargo(Vec<String>),
    Exclusions,
    Coverage,
    Mutants,
}

enum Verdict {
    Passed(Option<Duration>),
    Failed(Option<String>),
    Skipped(&'static str),
}

/// Runs every gate in order and stops at the first failure; the mutation gate tests only `shard` when given.
///
/// # Errors
/// Fails when a tool cannot be started, git fails, or a file cannot be read or written.
pub fn ci(
    os: HostOs,
    sys: &mut dyn System,
    out: &mut dyn Write,
    base: &str,
    shard: Option<&str>,
) -> anyhow::Result<bool> {
    if !prepare(os, sys, out) {
        return Ok(false);
    }
    let mut exclusions = Vec::new();
    let gates = [
        ("fmt", Gate::Cargo(strings(&["fmt", "--all", "--check"]))),
        (
            "clippy",
            Gate::Cargo(strings(&[
                "clippy",
                "--workspace",
                "--all-targets",
                "--locked",
                "--",
                "-D",
                "warnings",
            ])),
        ),
        ("check-exclusions", Gate::Exclusions),
        ("lint-tokens", Gate::Check(tokens::check)),
        ("check-docs", Gate::Check(docs::check)),
        ("check-identity", Gate::Check(identity::check)),
        ("deny", Gate::Cargo(strings(&["deny", "check"]))),
        ("coverage", Gate::Coverage),
        (
            "doc tests",
            Gate::Cargo(strings(&["test", "--workspace", "--doc", "--locked"])),
        ),
        // Stays last: in CI it leaves the last mutant's build in the shared target folder (docs/testing/strategy.md).
        ("mutants", Gate::Mutants),
    ];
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
            Gate::Mutants => mutants_on_diff(sys, base, shard, &exclusions)?,
        };
        if !report(out, name, &verdict) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Runs only the mutation gate of [`ci`] on the diff against `base`, limited to `shard` when given; CI runs the
/// second shard in a job of its own (ADR-0041).
///
/// # Errors
/// Fails when the exclusion table cannot be loaded, git fails, or `cargo mutants` cannot be started.
pub fn mutants(
    os: HostOs,
    sys: &mut dyn System,
    out: &mut dyn Write,
    base: &str,
    shard: Option<&str>,
) -> anyhow::Result<bool> {
    if !prepare(os, sys, out) {
        return Ok(false);
    }
    let exclusions = exclusions::load(sys)?;
    let verdict = mutants_on_diff(sys, base, shard, &exclusions)?;
    Ok(report(out, "mutants", &verdict))
}

/// Runs mutation testing on the whole workspace, without the time budget (scheduled weekly).
///
/// # Errors
/// Fails when the exclusion table cannot be loaded or `cargo mutants` cannot be started.
pub fn mutants_full(os: HostOs, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool> {
    if !prepare(os, sys, out) {
        return Ok(false);
    }
    let exclusions = exclusions::load(sys)?;
    let verdict = run_mutants(sys, &mutants_args(None, None, &exclusions))?;
    Ok(report(out, "mutants", &verdict))
}

/// Checks the FFmpeg build and gives every child process its environment; says whether the gates may run.
fn prepare(os: HostOs, sys: &mut dyn System, out: &mut dyn Write) -> bool {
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
/// Shards take every n-th mutant, so the slow mutants of one crate spread over all of them.
#[must_use]
pub fn mutants_args(
    diff_path: Option<&str>,
    shard: Option<&str>,
    exclusions: &[Exclusion],
) -> Vec<String> {
    let mut args = strings(&["mutants", "--workspace"]);
    if let Some(path) = diff_path {
        args.extend(["--in-diff".to_owned(), path.to_owned()]);
    }
    if let Some(shard) = shard {
        args.extend(strings(&["--shard", shard, "--sharding", "round-robin"]));
    }
    for exclusion in exclusions {
        args.extend(["--exclude".to_owned(), exclusion.glob.clone()]);
    }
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

fn mutants_on_diff(
    sys: &mut dyn System,
    base: &str,
    shard: Option<&str>,
    exclusions: &[Exclusion],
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
    let verdict = run_mutants(sys, &mutants_args(Some(DIFF_PATH), shard, exclusions))?;
    Ok(match verdict {
        Verdict::Passed(Some(elapsed)) => match check_budget(elapsed) {
            Ok(()) => verdict,
            Err(problem) => Verdict::Failed(Some(problem)),
        },
        other => other,
    })
}

/// Accepts a mutation run unless most of its mutants did not build (ADR-0043).
///
/// Settings that break every build, such as a cargo argument that a crate refuses, make cargo-mutants count each
/// mutant as unviable, and the run would pass without testing anything.
///
/// # Errors
/// Says how many of the mutants did not build.
pub fn check_unviable(unviable: usize, built: usize) -> Result<(), String> {
    if unviable >= UNVIABLE_FLOOR && unviable > built {
        return Err(format!(
            "{unviable} of {} mutants did not build, which points at the cargo-mutants settings, not the code",
            unviable + built
        ));
    }
    Ok(())
}

/// Runs cargo-mutants without the lists of an earlier run, then checks how many of its mutants built.
fn run_mutants(sys: &mut dyn System, args: &[String]) -> anyhow::Result<Verdict> {
    remove_dir_if_present(sys, MUTANTS_OUT)
        .with_context(|| format!("cannot remove {MUTANTS_OUT}"))?;
    let verdict = cargo(sys, args)?;
    if !matches!(verdict, Verdict::Passed(_)) {
        return Ok(verdict);
    }
    let unviable = listed(sys, "unviable")?;
    let built = ["caught", "missed", "timeout"]
        .into_iter()
        .map(|outcome| listed(sys, outcome))
        .sum::<anyhow::Result<usize>>()?;
    Ok(match check_unviable(unviable, built) {
        Ok(()) => verdict,
        Err(problem) => Verdict::Failed(Some(problem)),
    })
}

/// How many mutants cargo-mutants listed with this outcome; none when it wrote no list (a shard without mutants).
fn listed(sys: &dyn System, outcome: &str) -> anyhow::Result<usize> {
    let path = format!("{MUTANTS_OUT}/{outcome}.txt");
    match sys.read_to_string(&path) {
        Ok(list) => Ok(list.lines().count()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error).with_context(|| format!("cannot read {path}")),
    }
}

fn cargo(sys: &mut dyn System, args: &[String]) -> anyhow::Result<Verdict> {
    let outcome = sys
        .run("cargo", args)
        .with_context(|| format!("cannot start `cargo {}`", args.join(" ")))?;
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
fn report(out: &mut dyn Write, name: &str, verdict: &Verdict) -> bool {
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

fn strings(args: &[&str]) -> Vec<String> {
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
    pub(crate) const RUST_DIFF: &str =
        "diff --git a/xtask/src/lib.rs b/xtask/src/lib.rs\n+// change\n";
    const FLATPAK: &str = "packaging/flatpak/io.example.koma";
    const IDENTITY_MANIFEST: &str = "[package]\nauthors = [\"P\"]\n[package.metadata.packager]\nproductName = \"Koma\"\nidentifier = \"io.example.koma\"\npublisher = \"P\"\n[package.metadata.winresource]\nCompanyName = \"P\"\nProductName = \"Koma\"\n";
    const IDENTITY_METAINFO: &str =
        "<id>io.example.koma</id><name>Koma</name><developer id=\"x\"><name>P</name></developer>";
    const COVERAGE: &str = r"cargo llvm-cov --workspace --all-targets --locked --fail-under-lines 100 --fail-under-regions 100 --ignore-filename-regex (^|[/\\])(a\.rs)$";
    const MUTANTS: &str =
        "cargo mutants --workspace --in-diff target/xtask/mutants.diff --exclude a.rs";

    fn exclusion(glob: &str) -> Exclusion {
        Exclusion {
            glob: glob.to_owned(),
            reason: "r".to_owned(),
        }
    }

    pub(crate) fn passing_system(diff: &str) -> FakeSystem {
        FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_file(identity::MANIFEST, IDENTITY_MANIFEST)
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
                "cargo deny check",
                r"cargo llvm-cov --workspace --all-targets --locked --fail-under-lines 100 --fail-under-regions 100 --ignore-filename-regex (^|[/\\])(a\.rs)$",
                "cargo test --workspace --doc --locked",
                UNTRACKED,
                DIFF,
                "[remove] mutants.out",
                MUTANTS,
            ]
        );
        assert_eq!(sys.read_to_string(DIFF_PATH).unwrap(), RUST_DIFF);
        assert_eq!(
            output(out),
            "[ok] fmt (0.0 s)\n[ok] clippy (0.0 s)\n[ok] check-exclusions\n[ok] lint-tokens\n[ok] check-docs\n[ok] check-identity\n\
             [ok] deny (0.0 s)\n[ok] coverage (0.0 s)\n[ok] doc tests (0.0 s)\n[ok] mutants (0.0 s)\n"
        );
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
        assert!(output(out).contains("[ok] check-docs\n[ok] check-identity\n[ok] deny"));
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
        let mut sys = passing_system(RUST_DIFF).with_run(MUTANTS, true, 601);
        let mut out = Vec::new();
        assert!(!ci(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert!(output(out).ends_with(
            "[FAILED] mutants: took 601.0 s, over the 600 s budget; split the change\n"
        ));
    }

    #[test]
    fn budget_at_limit_passes() {
        assert_eq!(check_budget(MUTATION_BUDGET), Ok(()));
        assert!(check_budget(MUTATION_BUDGET + Duration::from_millis(1)).is_err());
    }

    pub(crate) const SHARD: &str = "cargo mutants --workspace --in-diff target/xtask/mutants.diff --shard 1/2 --sharding round-robin --exclude a.rs";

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
                "[remove] mutants.out",
                SHARD,
            ]
        );
        assert_eq!(sys.read_to_string(DIFF_PATH).unwrap(), RUST_DIFF);
        assert_eq!(output(out), "[ok] mutants (0.0 s)\n");
    }

    #[test]
    fn mutants_keeps_the_budget_for_each_shard() {
        let mut sys = passing_system(RUST_DIFF).with_run(SHARD, true, 601);
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", Some("1/2")).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] mutants: took 601.0 s, over the 600 s budget; split the change\n"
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
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run("cargo mutants --workspace --exclude a.rs", true, 3 * 3600);
        let mut out = Vec::new();
        assert!(mutants_full(HostOs::Linux, &mut sys, &mut out).unwrap());
        assert_eq!(
            sys.commands,
            vec![
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib",
                "[remove] mutants.out",
                "cargo mutants --workspace --exclude a.rs"
            ]
        );
        assert_eq!(output(out), "[ok] mutants (10800.0 s)\n");
    }

    #[test]
    fn mutants_full_that_cannot_start_is_an_error() {
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_unstartable("cargo mutants --workspace --exclude a.rs");
        assert!(mutants_full(HostOs::Linux, &mut sys, &mut Vec::new()).is_err());
    }

    /// Lines of a cargo-mutants list file.
    fn listed(count: usize) -> String {
        "a.rs: mutant\n".repeat(count)
    }

    /// A passing system whose cargo-mutants run left these lists.
    fn with_lists(
        sys: FakeSystem,
        unviable: usize,
        caught: usize,
        missed: usize,
        timeout: usize,
    ) -> FakeSystem {
        sys.with_file("mutants.out/unviable.txt", &listed(unviable))
            .with_file("mutants.out/caught.txt", &listed(caught))
            .with_file("mutants.out/missed.txt", &listed(missed))
            .with_file("mutants.out/timeout.txt", &listed(timeout))
    }

    #[test]
    fn a_few_unviable_mutants_are_normal() {
        assert_eq!(check_unviable(9, 0), Ok(()));
        assert_eq!(check_unviable(10, 10), Ok(()));
        assert_eq!(check_unviable(0, 0), Ok(()));
    }

    #[test]
    fn mostly_unviable_mutants_mean_broken_settings() {
        assert_eq!(
            check_unviable(10, 9),
            Err("10 of 19 mutants did not build, which points at the cargo-mutants settings, not the code".to_owned())
        );
    }

    #[test]
    fn mutants_fail_when_most_do_not_build() {
        let mut sys = with_lists(passing_system(RUST_DIFF), 12, 3, 0, 0);
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", Some("1/2")).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] mutants: 12 of 15 mutants did not build, which points at the cargo-mutants settings, not the code\n"
        );
    }

    #[test]
    fn missed_and_timed_out_mutants_were_built() {
        let mut sys = with_lists(passing_system(RUST_DIFF), 10, 4, 3, 3);
        let mut out = Vec::new();
        assert!(mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
    }

    #[test]
    fn the_lists_of_an_earlier_run_are_removed_first() {
        let mut sys = passing_system(RUST_DIFF);
        assert!(mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap());
        let at = |command: &str| sys.commands.iter().position(|run| run == command).unwrap();
        assert!(
            at("[remove] mutants.out")
                < at(
                    "cargo mutants --workspace --in-diff target/xtask/mutants.diff --exclude a.rs"
                )
        );
    }

    #[test]
    fn lists_that_cannot_be_removed_are_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_unwritable("mutants.out");
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot remove mutants.out");
    }

    #[test]
    fn an_unreadable_list_of_built_mutants_is_an_error() {
        let mut sys = passing_system(RUST_DIFF).with_unreadable("mutants.out/caught.txt");
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot read mutants.out/caught.txt");
    }

    #[test]
    fn unreadable_lists_are_an_error() {
        let mut sys = passing_system(RUST_DIFF)
            .with_file("mutants.out/unviable.txt", "")
            .with_unreadable("mutants.out/unviable.txt");
        let error = mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap_err();
        assert_eq!(error.to_string(), "cannot read mutants.out/unviable.txt");
    }

    #[test]
    fn a_full_run_fails_when_most_do_not_build() {
        let sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run("cargo mutants --workspace --exclude a.rs", true, 1);
        let mut sys = with_lists(sys, 30, 2, 0, 0);
        let mut out = Vec::new();
        assert!(!mutants_full(HostOs::Linux, &mut sys, &mut out).unwrap());
        assert!(output(out).starts_with("[FAILED] mutants: 30 of 32 mutants did not build"));
    }

    #[test]
    fn a_failed_run_is_not_counted() {
        let sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run("cargo mutants --workspace --exclude a.rs", false, 1)
            .with_unreadable("mutants.out/unviable.txt");
        let mut out = Vec::new();
        assert!(!mutants_full(HostOs::Linux, &mut with_lists(sys, 0, 0, 0, 0), &mut out).unwrap());
        assert_eq!(output(out), "[FAILED] mutants\n");
    }

    #[test]
    fn mutants_full_reports_failure() {
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run("cargo mutants --workspace --exclude a.rs", false, 1);
        let mut out = Vec::new();
        assert!(!mutants_full(HostOs::Linux, &mut sys, &mut out).unwrap());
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
        assert!(!mutants_full(HostOs::Linux, &mut sys, &mut out).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] ffmpeg: not built for the current pins; run cargo xtask ffmpeg build\n"
        );
        assert!(sys.commands.is_empty());
    }
}
