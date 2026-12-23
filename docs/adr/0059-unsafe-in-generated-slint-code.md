# ADR-0059: Unsafe code in generated Slint modules

- **Status:** Accepted (2026-12-23, owner approval)
- **Date:** 2026-12-23
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-23
- **Related:** refines [ADR-0019](0019-workspace-and-crate-boundaries.md) (which crates may contain `unsafe`) and the
  `forbid` wording of [ADR-0046](0046-development-viewer-crate.md) and
  [ADR-0049](0049-unforgeable-hardware-tokens-in-core.md); [step 7 design §3](../superpowers/specs/2026-12-23-koma-ui-step7-design.md#3-crate-layout)

## Context
The Rust code that `slint-build` 1.19.1 generates contains `#[allow(unsafe_code)]` (from the `ItemTreeVTable_static!`
macro). A crate with `#![forbid(unsafe_code)]` rejects that attribute, so `koma-ui` cannot use `forbid` at its root.
ADR-0019 lists the crates that may relax the rule, and `koma-ui` is not one of them. ADR-0046 gives `koma-viewer`
`#![forbid(unsafe_code)]`, and ADR-0049 says that `koma-player`, `koma-viewer`, `koma-ui` and `koma-app` remain
`#![forbid(unsafe_code)]`. For the two crates with generated Slint code that cannot hold at the crate root.

## Decision
- A crate that includes generated Slint code has `#![deny(unsafe_code)]` at its root.
- The generated code is included in one module, `ui.rs`, which holds nothing else and is the only one with
  `#[allow(unsafe_code)]`. It is a coverage exclusion.
- Every module that Koma writes in such a crate has `#![forbid(unsafe_code)]`.
- A test file that includes generated code of its own does the same: `crates/koma-ui/tests/theme.rs` allows
  `unsafe_code` on its `probe` module, which holds only the `include!`.
- This applies to `koma-ui`, and `koma-viewer` already works this way. For these two crates, `#![forbid(unsafe_code)]` in
  ADR-0046 and ADR-0049 means every module that Koma writes, not the crate root. Their reasons stand: neither crate has
  `unsafe` code of Koma's own. `koma-player` and `koma-app` keep `forbid` at the root; `koma-app` changes only if it
  includes generated Slint code itself.

## Consequences
- Koma's own interface code still cannot contain `unsafe`; the compiler checks it module by module.
- A new module needs its own `forbid` line, which a review must check.

## Alternatives considered
- A crate of its own for the generated code: rejected for now — the bindings and the code that fills them change together.
  It stays an option if the generated code makes the mutation gate too slow.
- `deny` without `forbid` in the modules: rejected — any module could then allow `unsafe` for itself.
