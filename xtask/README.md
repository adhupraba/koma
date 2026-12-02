# xtask

Development automation for Koma, run as `cargo xtask <command>` (alias in `.cargo/config.toml`). It holds the
gate every commit passes ([testing strategy](../docs/testing/strategy.md), [ADR-0008](../docs/adr/0008-testing-and-coverage.md)).

## Commands
| Command | What it checks |
|---|---|
| `check-exclusions` | Every row of [coverage-exclusions.md](../docs/testing/coverage-exclusions.md) has a path in backticks, a reason and a date, appears once, and matches a file |

## Public API
- `run(args, sys, out) -> ExitCode` — parses and runs a command; 0 = pass, 1 = fail or error, 2 = usage error.
- `System` — the boundary to the machine (`capture`, `read_to_string`); `RealSystem` is the real one, a scripted
  fake lives in the tests. Helpers `system::stdout_of` and `system::list_files` hold the decisions about exit status.
- `exclusions::{parse_table, validate, coverage_regex, check}`.

## Invariants
- Every decision is in pure, unit-tested code; `main.rs` and `real_system.rs` only pass parameters and are the
  only excluded files.
- Output goes to the `out` writer; write errors to the terminal are ignored.
- The coverage regex uses syntax valid both for the `regex` crate and for LLVM's POSIX-style engine, which
  `llvm-cov` applies to `--ignore-filename-regex` (found 2026-12-03: a `(?:` group silently matched nothing).

## How to test
`cargo test -p xtask`. Mutation testing: `cargo mutants --file 'xtask/src/*.rs' --exclude xtask/src/main.rs
--exclude xtask/src/real_system.rs` (flags `--in-diff`, `--exclude`, `--file`, `--in-place` checked in
cargo-mutants 27.1.0 on 2026-12-03).
