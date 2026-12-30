# ADR-0075: Interface logic without Slint in a crate of its own

- **Status:** Accepted (2026-12-30)
- **Date:** 2026-12-30
- **Proposed by:** Claude · **Approval:** Claude, under the project owner's delegation of 2026-12-28; not a choice the
  owner made
- **Supersedes in part:** [ADR-0019](0019-workspace-and-crate-boundaries.md): the crates of the workspace gain
  `koma-ui-model`, and `koma-ui` depends on it
- **Related:** [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md),
  [ADR-0059](0059-unsafe-in-generated-slint-code.md),
  [step 7 design §3](../superpowers/specs/2026-12-23-koma-ui-step7-design.md#3-crate-layout)

## Context

Every mutant of `koma-ui` compiled the crate again together with the code that Slint generates from its files: 65,642
lines for the tests' window and 33,193 for the interface, against about 6,000 lines of Koma's own code without tests.
The mutation gate has 900 s for each of its two shards.

Measured on 2026-12-30 on the Linux development machine, with mutants of the coming Files page (pull request 7f) and the
gate's test runner. The build time is the mean for each mutant:

| Where the mutated code is | Incremental | Build for each mutant |
|---|---|---|
| `koma-ui`, not incremental | 0 | 15.5 s |
| `koma-ui`, as CI builds | 1 | 5.8 s |
| A crate of its own, without Slint | 1 | 0.81 s |

- A mutant of the code that stays beside Slint (`bind`) took 6.9 s before the split and 6.2 s with it.
- Linking was 0.7 s of a 5.5 s compile of the unit tests; most of the rest was the generated code.
- All 1,252 mutants of the modules that would move, as they were on that branch, ran in 17 minutes in one run. Ten
  were missed, nine of them because only the tests of `bind` had caught them until then.
- CI's job logs show 9.8 s for each `koma-ui` mutant on Windows (pull request #121), so Windows sets the limit.
  Estimated for 7f, not measured: 1,230 to 1,430 s for a Windows shard without the split, over the budget, and about
  700 s with it.

The modules that decide what the shell does already named no Slint type. The
[step 11 design, section 4.1](../superpowers/specs/2026-12-28-step11-app-integration-design.md#41-where-the-code-goes)
turned down a new crate for view-models, because it would share or copy the generated types and gain nothing. Neither
holds: these modules use no generated type, and the gain is measured above.

## Decision

1. A new crate, `koma-ui-model`, holds the modules of `koma-ui` that name no Slint type, and the Fluent messages that
   `strings` reads.
2. It depends on `koma-core` and no other Koma crate, and outside Koma on `fluent-bundle` and `tracing`. It has no Slint
   and no IO. It has `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]` at its root.
3. `koma-ui` depends on `koma-ui-model`. It may still use `koma-core` and, for the video picture, `koma-render`, as
   ADR-0019 allows; today it needs neither. It keeps the `.slint` files, the generated code and `bind`, and re-exports
   the moved modules under their old names, so no caller changes.
4. A module of the interface goes into `koma-ui-model` unless it names a Slint type.

## Consequences

- The compiler now keeps Slint out of the interface's logic.
- The tests of `bind` no longer run for mutants of the moved code, so `koma-ui-model`'s own tests must catch them.
- A move without changes has no lines in a diff, so the gate tests no mutant for it. The pull request that moves the
  code therefore runs all mutants of the new crate once, and the weekly run repeats them.
- ADR-0059 stands as it is: the generated code stays in `koma-ui`.

## Alternatives considered

- Test builds with less or no debug information: rejected — 10 to 12 % only, and backtraces lose detail.
- Only the generated code in a crate of its own: not instead of this — every mutant still took 2.7 s. It stays possible,
  as ADR-0059 says, for the mutants that remain beside Slint.
- Another linker: rejected — linking is a small part of the time.
- Fewer test files for each mutant: rejected — they compile beside the unit tests, and it would mean fewer tests.
- More shards, a longer budget or skipped mutants: rejected — these are the owner's decisions, and are not needed.
