# ADR-0058: Duplicate crate versions are listed on demand

- **Status:** Accepted (2026-12-23, owner request to remove the warnings)
- **Date:** 2026-12-23
- **Proposed by:** Claude
- **Supersedes in part:** [ADR-0030](0030-supply-chain-and-release-engineering.md), only the point "duplicate versions reported"
- **Related:** [ADR-0039](0039-ncsa-for-the-fuzz-crate.md)

## Context
Every `cargo deny check` printed 26 duplicate-version warnings and one unused licence exception. Checked 2026-12-23 with
`cargo metadata`: apart from `syn`, at least one version of each duplicate is required only by crates outside the workspace
(mostly winit, Slint and wgpu and their dependencies). `koma-features` names `syn` 2 and 3 because the dependencies already
need both. So changing our own version requirements removes none of them. The licence exception is for
`libfuzzer-sys`, which only the `fuzz/` workspace uses, with the same `deny.toml`.

## Decision
- `multiple-versions = "allow"`: `cargo deny` no longer reports duplicate versions.
- `unused-license-exception = "allow"`: the `libfuzzer-sys` exception stays for the check of `fuzz/`.
- Duplicates are listed on demand with `cargo tree -d --target all --all-features`, for example when Slint or wgpu
  is upgraded.

The other rules of ADR-0030 stand.

## Consequences
- A warning from `cargo deny` in the gate is new and worth reading.
- A new duplicate, or a licence exception that is no longer needed, is not pointed out by the gate.

## Alternatives considered
- **A `skip` entry for each duplicate:** new duplicates would still show, but the list needs an edit at most dependency
  updates.
