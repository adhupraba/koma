# Phase 1 step 1a — workspace, gates and CI — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Cargo workspace whose `cargo xtask ci` gate (fmt, clippy, exclusions, tokens, docs, deny, 100 % coverage,
doc tests, mutants on the diff) runs locally and on Linux, Windows and macOS CI, with rulesets on `main` that
require it.

**Architecture:** One workspace member for now, `xtask` (lib + thin `main.rs`). All gate logic is pure and
unit-tested against a `System` trait; `RealSystem` (processes, files) and `FakeSystem` (tests) are its two
implementations. The coverage regex and the mutation excludes are generated from
`docs/testing/coverage-exclusions.md`, so the list is the single source. Product crates start in step 2.

**Tech Stack:** Rust 1.95.0 (edition 2024), `anyhow`, `regex`; cargo-llvm-cov 0.8.7, cargo-mutants 27.1.0,
cargo-deny 0.19.4 (versions installed or published on 2026-12-03); GitHub Actions on hosted runners.

**Spec:** [design doc](../specs/2026-12-01-koma-design.md) §6.1, §13; [ADR-0008](../../adr/0008-testing-and-coverage.md),
[ADR-0010](../../adr/0010-licensing-policy.md), [ADR-0011](../../adr/0011-trunk-based-development.md),
[ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0030](../../adr/0030-supply-chain-and-release-engineering.md),
[testing strategy](../../testing/strategy.md), AGENTS.md §3.

**Out of scope (plan 1b, written next):** `koma-app` skeleton, identity config, packaging, ad-hoc macOS signing,
release workflow, SBOM, checksums, attestations.

## Global Constraints
- Edition 2024; `rust-toolchain.toml` pins `1.95.0` with `rustfmt`, `clippy`, `llvm-tools`; `rust-version = "1.95"`; `Cargo.lock` committed.
- Workspace lints: clippy `all` and `pedantic` denied; `unwrap_used`, `expect_used`, `panic`, `todo`, `unimplemented`, `dbg_macro`, `print_stdout`, `print_stderr` denied; tests relax them only through `clippy.toml`. Every `#[allow]` carries a justifying comment.
- `xtask` uses `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]` in `lib.rs`; errors via `anyhow` (allowed in xtask); output goes through a `&mut dyn Write`, never `println!`.
- Coverage: 100 % lines and regions of everything not listed in `coverage-exclusions.md`; only humble files with no branching may be listed.
- Mutation: zero missed mutants on the diff; budget 10 minutes per run.
- Dependencies: crates.io only, MIT-compatible (ADR-0010); new runtime deps limited to `anyhow` and `regex`.
- GitHub Actions: third-party actions pinned by full commit SHA (record the tag in a comment); `permissions: contents: read` by default.
- No personal data or absolute home paths in files; commit messages per AGENTS.md §6 with the attribution trailer.
- Work happens on a short-lived branch from `main` after the `docs/approve-design` pull request merges (ADR-0011).

## Review Focus
1. **Windows paths.** Coverage reports absolute paths with `\`; the generated regex must match both separators (Task 1 test `regex_matches_both_separators`).
2. **CRLF content.** A file saved with CRLF before normalisation must give the same line numbers and headings (Task 3 `reports_line_and_column_with_crlf`, Task 4 `crlf_headings_are_parsed`).
3. **GitHub anchors.** Headings with links, inline code, apostrophes, em dashes, duplicates and Japanese text must slug exactly as GitHub does, or valid links are reported broken (Task 4 slug tests).
4. **Docs-only or unusual diffs.** A diff with no Rust files skips mutants instead of failing; an unknown base revision fails with a message naming it; untracked `.rs` files fail the gate instead of escaping mutation testing (Task 2 tests).
5. **Token-lint precision.** No false positives in comments, strings, `0px`, percentages or identifiers such as `item-16px`; no misses for `.5s`, `1.5px`, `-16px`, `#ABC` (Task 3 tests).

---

### Task 1: Workspace root, xtask skeleton and `check-exclusions`

**Files:**
- Create: `Cargo.toml` — `[workspace] members = ["xtask"], exclude = ["spikes"], resolver = "3"`; `[workspace.package] version = "0.1.0", edition = "2024", rust-version = "1.95", license = "MIT", repository = "https://github.com/adhupraba/koma", publish = false`; `[workspace.lints.clippy]` per Global Constraints (groups with `priority = -1`).
- Create: `rust-toolchain.toml` (`channel = "1.95.0"`, `components = ["rustfmt", "clippy", "llvm-tools"]`, `profile = "minimal"`).
- Create: `clippy.toml` — `allow-unwrap-in-tests`, `allow-expect-in-tests`, `allow-panic-in-tests`, `allow-dbg-in-tests`, `allow-print-in-tests` = true (keys accepted by clippy 1.95, checked 2026-12-03).
- Create: `.cargo/config.toml` — `[alias] xtask = "run --quiet --package xtask --"`.
- Create: `xtask/Cargo.toml` (workspace package fields, `[lints] workspace = true`, deps `anyhow`, `regex`), `xtask/README.md`.
- Create: `xtask/src/main.rs`, `lib.rs`, `cli.rs`, `system.rs`, `real_system.rs`, `fake_system.rs`, `exclusions.rs`.
- Modify: `docs/testing/coverage-exclusions.md` — replace the placeholder row with `xtask/src/main.rs` (wiring) and `xtask/src/real_system.rs` (process and file calls, parameter passing only).
- Modify: `docs/testing/strategy.md` §2 Exclusions row → "coverage regex and mutation excludes are generated from coverage-exclusions.md; every row has a path in backticks, a reason and a date, and matches a file" **[Call]**.
- Modify: `CONTRIBUTING.md` Development setup — toolchain now pinned; `cargo install --locked cargo-llvm-cov cargo-mutants cargo-deny`; "design phase" intro updated.

**Interfaces:**
- Produces:
  - `pub trait System { fn run(&mut self, program: &str, args: &[String]) -> std::io::Result<RunOutcome>; fn capture(&mut self, program: &str, args: &[String]) -> anyhow::Result<String>; fn read_to_string(&self, path: &str) -> std::io::Result<String>; fn write(&mut self, path: &str, contents: &str) -> std::io::Result<()>; }` — paths relative to the workspace root; `run` streams output, `capture` returns stdout and errors on non-zero exit with stderr in the message.
  - `pub struct RunOutcome { pub success: bool, pub elapsed: std::time::Duration }`
  - `pub struct RealSystem { root: PathBuf }`, `RealSystem::new(root: PathBuf)`; `main.rs` passes `concat!(env!("CARGO_MANIFEST_DIR"), "/..")` (no branching).
  - `#[cfg(test)] pub struct FakeSystem` — scripted `RunOutcome`/stdout per command line, an in-memory file map, and `pub commands: Vec<String>` recording each call as `"program arg arg"`.
  - `pub enum Command { CheckExclusions }` (later tasks add variants); `pub fn parse(args: &[String]) -> Result<Command, String>` (`Err` = usage text).
  - `pub fn run(args: &[String], sys: &mut dyn System, out: &mut dyn Write) -> ExitCode` — usage error → 2, gate failure → 1, success → 0.
  - `pub struct Exclusion { pub glob: String, pub reason: String }`
  - `pub fn parse_table(markdown: &str) -> Result<Vec<Exclusion>, Vec<String>>`
  - `pub fn validate(exclusions: &[Exclusion], files: &[String]) -> Vec<String>` (problems; empty = ok)
  - `pub fn coverage_regex(exclusions: &[Exclusion]) -> Option<String>` (`None` when the list is empty — an empty regex would exclude everything)
  - `pub fn check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>` — lists files with `git ls-files --cached --others --exclude-standard`.

- [ ] **Step 1: Write the failing tests** in `cli.rs` and `exclusions.rs`:
  - `parses_check_exclusions` → `Ok(Command::CheckExclusions)`; `unknown_command_is_usage_error` and `no_command_is_usage_error` → `Err` containing `"usage: cargo xtask"`.
  - `parse_table_reads_rows`: `| `xtask/src/main.rs` | wiring | 2026-12-03 |` → `Exclusion { glob: "xtask/src/main.rs", reason: "wiring" }`; header and separator rows ignored.
  - `row_without_backticked_path_is_rejected`, `row_without_reason_is_rejected`, `duplicate_glob_is_rejected` → `Err` naming the row.
  - `glob_matching_no_file_is_rejected` → `validate` reports `"xtask/src/gone.rs matches no file"`.
  - `star_matches_within_one_segment` (`xtask/src/*.rs` matches `xtask/src/a.rs`, not `xtask/src/x/a.rs`) and `double_star_matches_any_depth` (`**/out/*.rs` matches `a/b/out/c.rs`).
  - `regex_matches_both_separators`: regex from `xtask/src/main.rs` matches `/w/koma/xtask/src/main.rs` and `C:\w\koma\xtask\src\main.rs`; not `xtask/src/cli.rs` or `xtask/src/main.rs.bak`.
  - `no_exclusions_gives_no_regex` → `None`.
  - `check_reports_problems_and_fails` / `check_passes_on_valid_table` with `FakeSystem`; `run_maps_usage_error_to_exit_2`.
- [ ] **Step 2: Run** `cargo test -p xtask` — expected: compile errors / failures for the missing items.
- [ ] **Step 3: Implement.** Glob → regex: escape, `**/` → `(?:[^/\\]+[/\\])*`, `*` → `[^/\\]*`, `/` → `[/\\]`; whole regex `(?:^|[/\\])(?:g1|g2|…)$`. `validate` normalises file paths to `/` before matching.
- [ ] **Step 4: Run** `cargo test -p xtask` — PASS; `cargo xtask check-exclusions` — exit 0.
- [ ] **Step 5: Run the gate by hand** (`ci` arrives in Task 2): `cargo fmt --all --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`; `cargo llvm-cov --workspace --all-targets --locked --fail-under-lines 100 --fail-under-regions 100 --ignore-filename-regex '(?:^|[/\\])(?:xtask[/\\]src[/\\]main\.rs|xtask[/\\]src[/\\]real_system\.rs)$'`; `cargo mutants --in-place --file 'xtask/src/*.rs' --exclude xtask/src/main.rs --exclude xtask/src/real_system.rs` (first read `cargo mutants --help` and confirm `--in-diff`, `--exclude` and `--file` exist in 27.1.0; record the result in the xtask README). All clean, zero missed mutants.
- [ ] **Step 6: Commit** — `build: add workspace and xtask exclusions check`.

### Task 2: `cargo xtask ci` gate and `deny.toml`

**Files:**
- Create: `xtask/src/gates.rs`, `deny.toml`
- Modify: `xtask/src/cli.rs`, `lib.rs`, `xtask/README.md`, `docs/testing/strategy.md` §2, `CONTRIBUTING.md` (stage new files before `cargo xtask ci`).

**Interfaces:**
- Consumes: `System`, `RunOutcome`, `Exclusion`, `parse_table`, `coverage_regex`, `exclusions::check` (Task 1).
- Produces:
  - `Command::Ci { base: String }` (default `"HEAD"`; `--base <rev>`), `Command::MutantsFull`.
  - `pub const MUTATION_BUDGET: Duration = Duration::from_secs(600);`
  - `pub fn ci(sys: &mut dyn System, out: &mut dyn Write, base: &str) -> anyhow::Result<bool>`
  - `pub fn mutants_full(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>` (whole workspace, no budget; for the weekly job)
  - `pub fn coverage_args(exclusions: &[Exclusion]) -> Vec<String>`, `pub fn mutants_args(diff_path: Option<&str>, exclusions: &[Exclusion]) -> Vec<String>`, `pub fn touches_rust(diff: &str) -> bool`, `pub fn check_budget(elapsed: Duration) -> Result<(), String>`
  - Each later in-process check registers in `ci` with the same shape: `fn(&mut dyn System, &mut dyn Write) -> anyhow::Result<bool>`.

Gate order (fail fast, one line per gate: `[ok] name (1.2 s)`, `[FAILED] name`, `[skipped] name: reason` — ASCII for Windows consoles):
fmt → clippy → check-exclusions → deny (`cargo deny check`) → coverage (`cargo llvm-cov --workspace --all-targets --locked --fail-under-lines 100 --fail-under-regions 100 [--ignore-filename-regex R]`, which also runs the unit tests) → doc tests (`cargo test --workspace --doc --locked`) → mutants (`git ls-files --others --exclude-standard` must list no `.rs`; `git diff --merge-base <base> --no-color --no-ext-diff` written to `target/xtask/mutants.diff`; skipped when `touches_rust` is false; else `cargo mutants --in-diff target/xtask/mutants.diff --exclude G…` and `check_budget`).

`deny.toml` (keys as in `cargo deny init` 0.19.4): licences allow-list exactly as ADR-0010 (`MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Zlib`, `Unicode-3.0`, `Unicode-DFS-2016`, `CC0-1.0`, `MPL-2.0`), `unused-allowed-license = "allow"`, `[licenses.private] ignore = true`; `[advisories] yanked = "deny"`, `ignore = []` (an entry needs a reason and an expiry date); `[bans] wildcards = "deny"`, `allow-wildcard-paths = true`, `multiple-versions = "warn"`; `[sources] unknown-registry = "deny"`, `unknown-git = "deny"`. Slint's exception is added with Slint, not now.

- [ ] **Step 1: Write the failing tests** (FakeSystem):
  - `ci_defaults_base_to_head`, `ci_accepts_base`, `ci_base_without_value_is_usage_error`, `parses_mutants_full`.
  - `ci_runs_gates_in_order` → `fake.commands` equals the full ordered list above (exact strings).
  - `ci_stops_at_first_failing_gate` (clippy fails → nothing after it runs; returns `Ok(false)`; output contains `"[FAILED] clippy"`).
  - `coverage_args_omit_regex_without_exclusions`, `coverage_args_include_regex`.
  - `touches_rust_detects_rs_files` (`diff --git a/x/y.rs b/x/y.rs` → true; only `.md` → false; empty → false).
  - `mutants_skipped_when_diff_has_no_rust` (output `"[skipped] mutants: no Rust changes"`, no `cargo mutants` command, gate passes).
  - `untracked_rust_files_fail_the_gate` (message names the file and says to stage it).
  - `unknown_base_fails_naming_the_rev` (git diff capture error → message contains `origin/main`).
  - `mutation_budget_exceeded_fails` (601 s → `Err` containing `"split the change"`); `budget_at_limit_passes` (600 s).
  - `mutants_full_has_no_diff_and_no_budget` (args are `--workspace` plus excludes; 3 h elapsed still passes).
- [ ] **Step 2: Run** `cargo test -p xtask` — FAIL as expected.
- [ ] **Step 3: Implement** `gates.rs`, CLI variants and dispatch; `deny.toml`.
- [ ] **Step 4: Run** `git add -A && cargo xtask ci` — every gate `[ok]`, exit 0. Paste the summary into the commit's PR later.
- [ ] **Step 5: Commit** — `build(xtask): add ci gate and deny policy`.

### Task 3: `cargo xtask lint-tokens`

**Files:** Create `xtask/src/tokens.rs`; modify `cli.rs`, `lib.rs`, `gates.rs` (runs after check-exclusions), `xtask/README.md`.

**Interfaces:**
- Produces: `Command::LintTokens`; `pub enum LiteralKind { Colour, Length, Duration }`; `pub struct Violation { pub line: usize, pub column: usize, pub literal: String, pub kind: LiteralKind }`; `pub fn lint_source(source: &str) -> Vec<Violation>`; `pub fn is_theme_file(path: &str) -> bool` (under `crates/koma-ui/ui/theme/`, either separator); `pub fn check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>` (all listed `*.slint` files outside the theme folder; report `path:line:col: colour literal #fff — use a theme token`).

Rules (ADR-0007): comments (`//`, `/* */`) and `"…"` strings are blanked first, keeping positions. Colour = `#` + 3/4/6/8 hex digits not followed by an identifier character, `rgb(`, `rgba(`, `hsv(`, `Colors.<name>`. Length = number + `px|phx|pt|in|mm|cm|rem`; duration = number + `ms|s`; number = `\d+(\.\d+)?|\.\d+`, optionally negative; zero values allowed. A literal preceded by an identifier character, or by `-` that itself follows an identifier character, is part of an identifier (Slint identifiers contain `-` and digits). `%`, `deg` and unitless numbers are allowed **[Call]**.

- [ ] **Step 1: Failing tests:** `flags_hex_colour` (`"background: #1a1018;"` → Colour at 1:13), `flags_short_hex`, `flags_rgb_function`, `flags_named_colour`, `flags_length_px`, `flags_fractional_length` (`1.5px`, `.5phx`), `flags_negative_length` (`x: -16px`), `flags_duration_ms_and_s` (`120ms`, `.3s`), `allows_zero_length_and_duration` (`0px`, `0ms`, `0.0s`), `allows_percent_and_degrees`, `ignores_comments_and_strings`, `ignores_identifiers_with_digits` (`item-16px`, `x2`, `h1`), `reports_line_and_column_with_crlf` (`"a: 1;\r\nb: 2px;"` → 2:4), `theme_files_are_exempt`, `check_fails_on_violation_outside_theme`, `check_passes_without_slint_files`, `ci_runs_lint_tokens_after_exclusions`.
- [ ] **Step 2: Run** `cargo test -p xtask` — FAIL.
- [ ] **Step 3: Implement** `tokens.rs` and wire it in.
- [ ] **Step 4: Run** `git add -A && cargo xtask ci` — all `[ok]`.
- [ ] **Step 5: Commit** — `build(xtask): add theme token lint`.

### Task 4: `cargo xtask check-docs`

**Files:** Create `xtask/src/docs.rs`; modify `cli.rs`, `lib.rs`, `gates.rs` (after lint-tokens), `xtask/README.md`; fix every real problem the check finds in the docs, in this commit.

**Interfaces:**
- Produces: `Command::CheckDocs`; `pub fn slug(heading: &str) -> String`; `pub fn anchors(markdown: &str) -> HashSet<String>`; `pub struct Link { pub line: usize, pub target: String }`, `pub fn links(markdown: &str) -> Vec<Link>`; `pub fn link_problems(files: &BTreeMap<String, String>, all_paths: &[String]) -> Vec<String>`; `pub fn missing_readmes(paths: &[String]) -> Vec<String>`; `pub fn adr_index_problems(index: &str, adrs: &BTreeMap<String, String>) -> Vec<String>`; `pub fn check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>`.

Rules: Markdown files = listed `*.md` files. Slug as GitHub renders it: link syntax reduced to its text, backticks and `*` removed, lower-cased, every character that is not a letter, number, mark, space, `-` or `_` dropped, spaces → `-` (no collapsing); duplicates get `-1`, `-2`. Headings and links inside fenced code blocks and inline code are ignored. Links with a scheme (`http:`, `https:`, `mailto:`) are not checked. A relative link resolves from the linking file's folder; it must name a listed file or a folder containing one, and its `#anchor` (when the target is Markdown) must exist. READMEs: every folder with a `Cargo.toml` other than the root has `README.md`. ADR index: every `docs/adr/NNNN-*.md` appears in the index table, and the first word of its index status equals the first word of the file's `**Status:**` line.

- [ ] **Step 1: Failing tests:** `slug_lowercases_and_hyphenates` (`"Phase 0 — Spikes"` → `"phase-0--spikes"`), `slug_uses_link_text` (`"7.2 Segment model — [ADR-0012](x.md)"` → `"72-segment-model--adr-0012"`), `slug_drops_code_ticks_and_apostrophes` (`"Binaries under Slint's Royalty-free licence"` → `"binaries-under-slints-royalty-free-licence"`), `slug_keeps_non_ascii_letters` (`"コマ"` → `"コマ"`), `duplicate_headings_get_suffixes`, `headings_in_code_fences_are_ignored`, `crlf_headings_are_parsed`, `links_skip_urls_and_code`, `broken_file_link_is_reported` (`"docs/a.md:3: missing file ../b.md"`), `broken_anchor_is_reported`, `same_file_anchor_resolves`, `links_resolve_relative_to_file_folder`, `links_to_folders_resolve`, `crate_without_readme_is_reported`, `adr_missing_from_index_is_reported`, `index_status_mismatch_is_reported`, `ci_runs_check_docs_after_lint_tokens`.
- [ ] **Step 2: Run** `cargo test -p xtask` — FAIL.
- [ ] **Step 3: Implement** `docs.rs` and wire it in.
- [ ] **Step 4: Run** `cargo xtask check-docs`; fix each reported real problem in the docs (a reported problem that is a checker bug gets a failing test first).
- [ ] **Step 5: Run** `git add -A && cargo xtask ci` — all `[ok]`.
- [ ] **Step 6: Commit** — `build(xtask): add docs check`.

### Task 5: CI on three OSes, scheduled jobs, Dependabot

**Files:** Create `.github/workflows/ci.yml`, `.github/workflows/scheduled.yml`, `.github/dependabot.yml`; modify `CONTRIBUTING.md` (what CI runs), `docs/verify-register.md` (close or add rows for facts checked here).

- `ci.yml`: on `pull_request` and `push` to `main`; `permissions: contents: read`; concurrency cancels superseded pull-request runs. Job `gate`, name `gate / ${{ matrix.label }}` with labels `linux`, `windows`, `macos` on `ubuntu-latest`, `windows-latest`, `macos-latest`, `fail-fast: false`, `timeout-minutes: 45`. Steps: `actions/checkout` (`fetch-depth: 0`), `rustup toolchain install` (reads `rust-toolchain.toml`; rustup 1.29 **[Verify]** on each runner), `Swatinem/rust-cache`, `taiki-e/install-action` with `cargo-llvm-cov@0.8.7,cargo-mutants@27.1.0,cargo-deny@0.19.4`, then `cargo xtask ci --base origin/${{ github.base_ref }}` on pull requests and `--base HEAD~1` on pushes (bash shell).
- `scheduled.yml`: daily `cargo deny check advisories` on Linux; on failure, open an issue labelled `advisory` unless one is open (`permissions: issues: write` for that job only); weekly `cargo xtask mutants-full` on Linux. Fuzzing and nightly branch coverage are added when parsers exist.
- `dependabot.yml`: `cargo` and `github-actions`, weekly, one group each; ignore `slint*`, `i-slint-*`, `wgpu*`, `skia-*` (upgraded by hand, ADR-0030).

- [ ] **Step 1:** Look up the current release tag and full commit SHA of each action on GitHub; pin `uses: owner/action@<sha> # vX.Y.Z (checked YYYY-MM-DD)`.
- [ ] **Step 2:** `cargo xtask ci` locally — all `[ok]` (the docs check now covers CONTRIBUTING).
- [ ] **Step 3: Commit** — `ci: run the gate on linux, windows and macos`.
- [ ] **Step 4:** With the owner's go-ahead, push the branch and open the pull request (template filled, gate output pasted). Expected: `gate / linux`, `gate / windows`, `gate / macos` all green; record each run's duration against the 30-minute target in the PR. A failure is debugged on the branch, test-first.
- [ ] **Step 5:** Independent review of the whole branch (separate reviewer), fixes, then the owner merges.

### Task 6: Rulesets on `main`

**Files:** Create `.github/rulesets/main-protection.json`, `.github/rulesets/code-owner-review.json`; modify `CONTRIBUTING.md` ("Repository settings": how to apply them), `docs/verify-register.md` (close V-62), `docs/roadmap.md` (step 1a done).

- `main-protection.json`: target `~DEFAULT_BRANCH`, no bypass actors; rules `deletion`, `non_fast_forward`, `required_linear_history`, `pull_request` (0 approvals, `allowed_merge_methods: ["squash", "rebase"]`, review threads resolved), `required_status_checks` (strict; contexts `gate / linux`, `gate / windows`, `gate / macos`).
- `code-owner-review.json`: target `~DEFAULT_BRANCH`; rule `pull_request` with `require_code_owner_review: true` and 1 approval; bypass actor = repository admin role with bypass mode "pull requests only".

- [ ] **Step 1:** Check every field name and the admin-role bypass actor against GitHub's REST reference for repository rulesets; record the URL and date in CONTRIBUTING.
- [ ] **Step 2: Commit** on a new short branch — `ci: add rulesets for main`; PR, CI green, owner merges.
- [ ] **Step 3:** With the owner's go-ahead, apply both: `gh api --method POST repos/adhupraba/koma/rulesets --input .github/rulesets/<file>.json`.
- [ ] **Step 4: Verify** `gh api repos/adhupraba/koma/rules/branches/main` lists the rules of both rulesets; the next pull request shows the three required checks and, for a CODEOWNERS path, the owner's bypass option. Close V-62 with the source and date.
