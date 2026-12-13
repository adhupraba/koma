# ADR-0043: The mutation gate fails when a mutant did not build for another reason than rustc

- **Status:** Accepted
- **Date:** 2026-12-13
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-13
- **Related:** refines [ADR-0008](0008-testing-and-coverage.md) (the mutation gate); follows
  [ADR-0042](0042-mutation-tests-with-nextest.md); [testing strategy](../testing/strategy.md)

## Context
cargo-mutants counts a mutant whose build fails as unviable, and unviable mutants do not fail a run. A setting that
breaks every build therefore makes the gate pass without testing anything. While ADR-0042 was being written,
`additional_cargo_args = ["--lib", "--bins", "--test", "*"]` did exactly that: cargo refuses `--test '*'` in a crate
without integration tests, the unmutated baseline (built for crates that have them) still passed, and a full run found
2113 of 2230 mutants unviable and passed.

A first version of this check failed runs in which most mutants were unviable. Review showed it was the wrong
signal: FFI code gives four or five unbuildable mutants per function (values its pointer and handle types cannot
take), so a legitimate change could fail, while a broken setting in a run with few mutants slipped under it.

The build logs tell the two apart (checked 2026-12-13 with cargo-mutants 27.1.0): a mutant that rustc rejects has
`error[E…]` and cargo's `error: could not compile …` in its log; a mutant that a setting stopped has only cargo's own
error, such as ``error: no test target matches pattern `*` in `xtask@0.1.0` package``.

## Decision
- After every cargo-mutants run that passed (the diff gate, each shard, and the weekly full run), `xtask` reads the
  log of every unviable mutant, found in `mutants.out/outcomes.json`, and fails the gate when no line of the log
  starts with `error: could not compile` (the log begins with the mutation's diff, whose lines cannot start so). The number of logs found must match `mutants.out/unviable.txt`, so a change in cargo-mutants'
  output format stops the gate instead of turning the check off.
- `xtask` removes `mutants.out` before the run, because cargo-mutants writes no output when the diff leaves no
  mutant to test, and passes `--output .`, so neither `CARGO_MUTANTS_OUTPUT` nor a config moves the files it reads.

## Consequences
- Broken settings fail the gate with the path of a log to read, even when only one mutant is affected.
- Code that gives many unbuildable mutants, such as FFI wrappers, still passes.
- The check reads `outcomes.json` with a pattern that relies on its field order (`summary` before `log_path`);
  a cargo-mutants update that changes it fails the gate loudly and needs this pattern updated.
