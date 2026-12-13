# ADR-0043: The mutation gate fails when most mutants do not build

- **Status:** Accepted
- **Date:** 2026-12-13
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-13
- **Related:** refines [ADR-0008](0008-testing-and-coverage.md) (the mutation gate); follows
  [ADR-0042](0042-mutation-tests-with-nextest.md); [testing strategy](../testing/strategy.md)

## Context
cargo-mutants counts a mutant whose build fails as unviable, and unviable mutants do not fail a run. A setting that
breaks every build therefore makes the gate pass without testing anything. While ADR-0042 was being written,
`additional_cargo_args = ["--lib", "--bins", "--test", "*"]` did exactly that: cargo refuses `--test '*'` in a crate
without integration tests, the unmutated baseline (built for the whole workspace) still passed, and a full run found
2113 of 2230 mutants unviable and passed.

Normal runs (2026-12-13): 208 of 2231 mutants unviable in a full run (9 %); at most 13 of 62 in one shard of #35
(21 %). Small diffs can be mostly unviable, for example a function whose return type has no default value.

## Decision
- After every cargo-mutants run that passed (the diff gate, each shard, and the weekly full run), `xtask` counts the
  lines of `mutants.out/unviable.txt` against `caught.txt`, `missed.txt` and `timeout.txt`, and fails the gate
  when at least 10 mutants are unviable and they outnumber those that built.
- `xtask` removes `mutants.out` before the run, so a shard without mutants, for which cargo-mutants writes no lists,
  is never judged by the lists of an earlier run.

## Consequences
- Broken settings fail the gate with a message that points at them, instead of passing silently.
- A change whose mutants mostly cannot build, with 10 or more of them, fails too; such a change is rare, and its
  unviable mutants usually mean code that cargo-mutants cannot mutate usefully. If it happens for a good reason, this
  ADR is superseded rather than the gate weakened.
