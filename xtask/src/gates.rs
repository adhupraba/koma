//! The `ci` gate: every check a commit must pass, in order, stopping at the first failure
//! ([testing strategy §2](../../docs/testing/strategy.md)).

use crate::exclusions::{self, Exclusion, coverage_regex};
use crate::ffmpeg::env;
use crate::system::{System, remove_dir_if_present, stdout_of};
use crate::tools::HostOs;
use crate::{docs, identity, tokens};
use anyhow::Context;
use regex::Regex;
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

/// Where the diff for `cargo mutants --in-diff` is written.
pub const DIFF_PATH: &str = "target/xtask/mutants.diff";

/// Package directories whose pure, short test suites run faster under `cargo test` than under
/// cargo-nextest in the mutation gate (ADR-0053). Their tests have no multi-second waits, so running
/// all of a crate's tests in one process per test binary is cheaper than nextest's one process per
/// test, especially on macOS.
const CARGO_TEST_DIRS: &[&str] = &[
    "crates/koma-core/",
    "crates/koma-sources/",
    "crates/koma-subs/",
    "xtask/",
];

/// cargo-mutants configuration that selects `cargo test` for [`CARGO_TEST_DIRS`].
const CARGO_TEST_CONFIG: &str = ".cargo/mutants-cargo.toml";

/// The glob matching every file in [`CARGO_TEST_DIRS`], for cargo-mutants' `--file` and `--exclude`.
fn cargo_test_glob() -> String {
    format!(
        "{{{}}}/**",
        CARGO_TEST_DIRS
            .iter()
            .map(|dir| dir.trim_end_matches('/'))
            .collect::<Vec<_>>()
            .join(",")
    )
}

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
    in_place: bool,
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
            Gate::Mutants => mutants_on_diff(sys, base, shard, in_place, &exclusions)?,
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
    let verdict = mutants_on_diff(sys, base, shard, in_place, &exclusions)?;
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
    let verdict = run_mutant_groups(sys, None, None, false, &exclusions, (true, true), false)?;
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
    in_place: bool,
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
    let groups = touched_test_groups(&diff);
    run_mutant_groups(
        sys,
        Some(DIFF_PATH),
        shard,
        in_place,
        exclusions,
        groups,
        true,
    )
}

/// Which test-runner groups a diff needs: Rust files whose post-image path is under [`CARGO_TEST_DIRS`]
/// run with `cargo test`, all other Rust files with cargo-nextest.
fn touched_test_groups(diff: &str) -> (bool, bool) {
    let mut cargo_test = false;
    let mut nextest = false;
    for line in diff.lines().filter(|line| line.starts_with("diff --git ")) {
        let Some((_, path)) = line.rsplit_once(" b/") else {
            continue;
        };
        if !is_rust_file(path) {
            continue;
        }
        if CARGO_TEST_DIRS.iter().any(|dir| path.starts_with(dir)) {
            cargo_test = true;
        } else {
            nextest = true;
        }
    }
    (cargo_test, nextest)
}

/// Runs the cargo-mutants invocations for the test-runner groups present and sums their elapsed times.
/// With `limited`, each group's elapsed time is checked against [`MUTATION_BUDGET`] before the next runs.
fn run_mutant_groups(
    sys: &mut dyn System,
    diff_path: Option<&str>,
    shard: Option<&str>,
    in_place: bool,
    exclusions: &[Exclusion],
    (cargo_test, nextest): (bool, bool),
    limited: bool,
) -> anyhow::Result<Verdict> {
    let mut elapsed = Duration::ZERO;
    let glob = cargo_test_glob();
    if cargo_test {
        let mut args = mutants_args(diff_path, shard, in_place, exclusions);
        args.extend([
            "--config".to_owned(),
            CARGO_TEST_CONFIG.to_owned(),
            "--file".to_owned(),
            glob.clone(),
        ]);
        match run_mutants(sys, &args)? {
            Verdict::Passed(Some(time)) => {
                elapsed += time;
                if limited && let Err(problem) = check_budget(elapsed) {
                    return Ok(Verdict::Failed(Some(problem)));
                }
            }
            other => return Ok(other),
        }
    }
    if nextest {
        let mut args = mutants_args(diff_path, shard, in_place, exclusions);
        if cargo_test {
            args.extend(["--exclude".to_owned(), glob]);
        }
        match run_mutants(sys, &args)? {
            Verdict::Passed(Some(time)) => {
                elapsed += time;
                if limited && let Err(problem) = check_budget(elapsed) {
                    return Ok(Verdict::Failed(Some(problem)));
                }
            }
            other => return Ok(other),
        }
    }
    Ok(Verdict::Passed(Some(elapsed)))
}

/// The logs of the mutants that cargo-mutants found unviable, from its `outcomes.json`.
#[must_use]
pub fn unviable_logs(outcomes: &str) -> Vec<&str> {
    UNVIABLE_LOG
        .captures_iter(outcomes)
        .filter_map(|found| found.get(1))
        .map(|log| log.as_str())
        .collect()
}

/// Runs cargo-mutants without the output of an earlier run, then checks that every mutant that did not build was
/// rejected by rustc (ADR-0043).
///
/// Settings that break every build, such as a cargo argument that a crate refuses, make cargo-mutants count each
/// mutant as unviable, and the run would pass without testing anything.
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
    let logs = unviable_logs(&outcomes);
    let listed = read_if_present(sys, &format!("{MUTANTS_OUT}/unviable.txt"))?.unwrap_or_default();
    if logs.len() != listed.lines().count() {
        anyhow::bail!(
            "cannot find the log of every unviable mutant in {MUTANTS_OUT}/outcomes.json"
        );
    }
    for log in logs {
        let path = format!("{MUTANTS_OUT}/{log}");
        let text = sys
            .read_to_string(&path)
            .with_context(|| format!("cannot read {path}"))?;
        let plain = COLOUR.replace_all(&text, "");
        if !plain.lines().any(|line| line.starts_with(COMPILE_ERROR)) {
            return Ok(Verdict::Failed(Some(format!(
                "a mutant did not build, but rustc did not reject it ({path}); check the cargo-mutants settings"
            ))));
        }
    }
    Ok(verdict)
}

/// The contents of `path`, or `None` when there is no such file.
fn read_if_present(sys: &dyn System, path: &str) -> anyhow::Result<Option<String>> {
    match sys.read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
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
    pub(crate) const RUST_DIFF: &str = "diff --git a/crates/koma-player/src/player.rs b/crates/koma-player/src/player.rs\n+// change\n";
    pub(crate) const CARGO_TEST_DIFF: &str =
        "diff --git a/crates/koma-subs/src/ttml.rs b/crates/koma-subs/src/ttml.rs\n+// change\n";
    pub(crate) const MIXED_DIFF: &str = concat!(
        "diff --git a/crates/koma-subs/src/ttml.rs b/crates/koma-subs/src/ttml.rs\n",
        "+// change\n",
        "diff --git a/crates/koma-player/src/player.rs b/crates/koma-player/src/player.rs\n",
        "+// change\n",
    );
    const FLATPAK: &str = "packaging/flatpak/io.example.koma";
    const IDENTITY_MANIFEST: &str = "[package]\nauthors = [\"P\"]\n[package.metadata.packager]\nproductName = \"Koma\"\nidentifier = \"io.example.koma\"\npublisher = \"P\"\n[package.metadata.winresource]\nCompanyName = \"P\"\nProductName = \"Koma\"\n";
    const IDENTITY_METAINFO: &str =
        "<id>io.example.koma</id><name>Koma</name><developer id=\"x\"><name>P</name></developer>";
    const COVERAGE: &str = r"cargo llvm-cov --workspace --all-targets --locked --fail-under-lines 100 --fail-under-regions 100 --ignore-filename-regex (^|[/\\])(a\.rs)$";
    const MUTANTS: &str =
        "cargo mutants --workspace --output . --in-diff target/xtask/mutants.diff --exclude a.rs";
    const CARGO_TEST_MUTANTS: &str = "cargo mutants --workspace --output . --in-diff target/xtask/mutants.diff --exclude a.rs --config .cargo/mutants-cargo.toml --file {crates/koma-core,crates/koma-sources,crates/koma-subs,xtask}/**";
    const CARGO_TEST_SHARD: &str = "cargo mutants --workspace --output . --in-diff target/xtask/mutants.diff --shard 1/2 --sharding round-robin --exclude a.rs --config .cargo/mutants-cargo.toml --file {crates/koma-core,crates/koma-sources,crates/koma-subs,xtask}/**";
    const NEXTEST_IN_MIXED: &str = "cargo mutants --workspace --output . --in-diff target/xtask/mutants.diff --exclude a.rs --exclude {crates/koma-core,crates/koma-sources,crates/koma-subs,xtask}/**";
    const FULL_CARGO_TEST: &str = "cargo mutants --workspace --output . --exclude a.rs --config .cargo/mutants-cargo.toml --file {crates/koma-core,crates/koma-sources,crates/koma-subs,xtask}/**";
    const FULL_NEXTEST: &str = "cargo mutants --workspace --output . --exclude a.rs --exclude {crates/koma-core,crates/koma-sources,crates/koma-subs,xtask}/**";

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

    /// Runs [`super::ci`] in the default copy mode, which is required on developer machines.
    fn ci(
        os: HostOs,
        sys: &mut dyn System,
        out: &mut dyn Write,
        base: &str,
        shard: Option<&str>,
    ) -> anyhow::Result<bool> {
        super::ci(os, sys, out, base, shard, false)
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

    pub(crate) const SHARD: &str = "cargo mutants --workspace --output . --in-diff target/xtask/mutants.diff --shard 1/2 --sharding round-robin --exclude a.rs";
    pub(crate) const SHARD_IN_PLACE: &str = "cargo mutants --workspace --output . --in-place --in-diff target/xtask/mutants.diff --shard 1/2 --sharding round-robin --exclude a.rs";

    #[test]
    fn groups_rust_diff_by_post_image_path() {
        assert_eq!(
            cargo_test_glob(),
            "{crates/koma-core,crates/koma-sources,crates/koma-subs,xtask}/**"
        );
        for dir in CARGO_TEST_DIRS {
            let diff = format!("diff --git a/{dir}src/x.rs b/{dir}src/x.rs\n");
            assert_eq!(touched_test_groups(&diff), (true, false), "{dir}");
        }
        assert_eq!(touched_test_groups(RUST_DIFF), (false, true));
        assert_eq!(touched_test_groups(MIXED_DIFF), (true, true));
        let fast_to_slow = concat!(
            "diff --git a/crates/koma-subs/src/x.rs b/crates/koma-player/src/x.rs\n",
            "similarity index 80%\n",
            "rename from crates/koma-subs/src/x.rs\n",
            "rename to crates/koma-player/src/x.rs\n",
            "--- a/crates/koma-subs/src/x.rs\n",
            "+++ b/crates/koma-player/src/x.rs\n",
            "@@ -1 +1 @@\n-// old\n+// new\n",
        );
        assert_eq!(touched_test_groups(fast_to_slow), (false, true));
        let slow_to_fast = concat!(
            "diff --git a/crates/koma-player/src/x.rs b/crates/koma-subs/src/x.rs\n",
            "similarity index 80%\n",
            "rename from crates/koma-player/src/x.rs\n",
            "rename to crates/koma-subs/src/x.rs\n",
            "--- a/crates/koma-player/src/x.rs\n",
            "+++ b/crates/koma-subs/src/x.rs\n",
            "@@ -1 +1 @@\n-// old\n+// new\n",
        );
        assert_eq!(touched_test_groups(slow_to_fast), (true, false));
        for near in ["crates/koma-subs2/src/x.rs", "xtask-extra/src/x.rs"] {
            let diff = format!("diff --git a/{near} b/{near}\n");
            assert_eq!(touched_test_groups(&diff), (false, true), "{near}");
        }
        let non_rust = "diff --git a/crates/koma-subs/README.md b/crates/koma-subs/README.md\n";
        assert_eq!(touched_test_groups(non_rust), (false, false));
        let malformed = "diff --git broken\n";
        assert_eq!(touched_test_groups(malformed), (false, false));
        let docs = concat!(
            "diff --git a/docs/README.md b/docs/README.md\n+see x.rs\n",
            "not a diff line\n",
        );
        assert_eq!(touched_test_groups(docs), (false, false));
    }

    #[test]
    fn cargo_test_diff_uses_cargo_test_config() {
        let mut sys = passing_system(CARGO_TEST_DIFF);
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
                CARGO_TEST_SHARD,
            ]
        );
        assert_eq!(output(out), "[ok] mutants (0.0 s)\n");
    }

    #[test]
    fn mixed_diff_runs_both_groups_and_sums_time() {
        let mut sys = passing_system(MIXED_DIFF)
            .with_run(CARGO_TEST_MUTANTS, true, 3)
            .with_run(NEXTEST_IN_MIXED, true, 4);
        let mut out = Vec::new();
        assert!(mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(
            sys.commands,
            vec![
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib",
                UNTRACKED,
                DIFF,
                "[remove] mutants.out",
                CARGO_TEST_MUTANTS,
                "[remove] mutants.out",
                NEXTEST_IN_MIXED,
            ]
        );
        assert_eq!(output(out), "[ok] mutants (7.0 s)\n");
    }

    #[test]
    fn mixed_diff_budget_sums_both_groups() {
        let mut sys = passing_system(MIXED_DIFF)
            .with_run(CARGO_TEST_MUTANTS, true, 500)
            .with_run(NEXTEST_IN_MIXED, true, 401);
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(
            output(out),
            "[FAILED] mutants: took 901.0 s, over the 900 s budget; split the change\n"
        );
    }

    #[test]
    fn first_group_over_budget_stops_before_the_nextest_group() {
        let mut sys = passing_system(MIXED_DIFF).with_run(CARGO_TEST_MUTANTS, true, 901);
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(
            sys.commands,
            vec![
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib",
                UNTRACKED,
                DIFF,
                "[remove] mutants.out",
                CARGO_TEST_MUTANTS,
            ]
        );
        assert_eq!(
            output(out),
            "[FAILED] mutants: took 901.0 s, over the 900 s budget; split the change\n"
        );
    }

    #[test]
    fn mixed_diff_nextest_failure_reports_failure() {
        let mut sys = passing_system(MIXED_DIFF)
            .with_run(CARGO_TEST_MUTANTS, true, 2)
            .with_run(NEXTEST_IN_MIXED, false, 1);
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(output(out), "[FAILED] mutants\n");
        assert_eq!(sys.commands.len(), 8);
    }

    #[test]
    fn mixed_diff_passes_in_place_to_both_groups() {
        let mut sys = passing_system(MIXED_DIFF);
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
        let mutants_runs: Vec<&String> = sys
            .commands
            .iter()
            .filter(|command| command.starts_with("cargo mutants"))
            .collect();
        assert_eq!(mutants_runs.len(), 2);
        for command in mutants_runs {
            assert!(command.contains("--in-place"), "{command}");
            assert!(command.contains("--shard 1/2"), "{command}");
        }
    }

    #[test]
    fn cargo_test_group_failure_stops_before_the_nextest_group() {
        let mut sys = passing_system(MIXED_DIFF).with_run(CARGO_TEST_MUTANTS, false, 5);
        let mut out = Vec::new();
        assert!(!mutants(HostOs::Linux, &mut sys, &mut out, "HEAD", None).unwrap());
        assert_eq!(
            sys.commands,
            vec![
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib",
                UNTRACKED,
                DIFF,
                "[remove] mutants.out",
                CARGO_TEST_MUTANTS,
            ]
        );
        assert_eq!(output(out), "[FAILED] mutants\n");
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
                true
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
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run(FULL_CARGO_TEST, true, 3 * 3600);
        let mut out = Vec::new();
        assert!(mutants_full(HostOs::Linux, &mut sys, &mut out).unwrap());
        assert_eq!(
            sys.commands,
            vec![
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install",
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib",
                "[remove] mutants.out",
                FULL_CARGO_TEST,
                "[remove] mutants.out",
                FULL_NEXTEST,
            ]
        );
        assert_eq!(output(out), "[ok] mutants (10800.0 s)\n");
    }

    #[test]
    fn mutants_full_that_cannot_start_is_an_error() {
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_unstartable(FULL_CARGO_TEST);
        assert!(mutants_full(HostOs::Linux, &mut sys, &mut Vec::new()).is_err());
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

    /// A system whose cargo-mutants run left these unviable mutants, each with its log.
    fn with_unviable(sys: FakeSystem, logs: &[(&str, &str)]) -> FakeSystem {
        let names: Vec<&str> = logs.iter().map(|(name, _)| *name).collect();
        let listed = "a: mutant\n".repeat(names.len());
        let sys = sys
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
        let mut sys =
            passing_system(RUST_DIFF).with_file("mutants.out/outcomes.json", &outcomes(&[]));
        assert!(mutants(HostOs::Linux, &mut sys, &mut Vec::new(), "HEAD", None).unwrap());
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
        let sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run(FULL_CARGO_TEST, true, 1);
        let mut sys = with_unviable(sys, &[("log/a.log", REFUSED)]);
        let mut out = Vec::new();
        assert!(!mutants_full(HostOs::Linux, &mut sys, &mut out).unwrap());
        assert!(output(out).starts_with("[FAILED] mutants: a mutant did not build"));
    }

    #[test]
    fn a_failed_run_is_not_inspected() {
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run(FULL_CARGO_TEST, false, 1)
            .with_unreadable("mutants.out/outcomes.json");
        let mut out = Vec::new();
        assert!(!mutants_full(HostOs::Linux, &mut sys, &mut out).unwrap());
        assert_eq!(output(out), "[FAILED] mutants\n");
    }

    #[test]
    fn mutants_full_reports_failure() {
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(crate::exclusions::PATH, TABLE)
            .with_run(FULL_CARGO_TEST, false, 1);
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
