# ADR-0039: NCSA for the fuzz crate

- **Status:** Accepted (2026-12-11)
- **Date:** 2026-12-11
- **Proposed by:** Claude, from the review of phase 1 step 3b task 17 · **Approval:** Claude, with the owner's delegation, 2026-12-11
- **Related:** [ADR-0010](0010-licensing-policy.md), [ADR-0026](0026-security-model.md), [ADR-0033](0033-ffmpeg-raw-bindings.md)

## Context
ADR-0026 asks for a `cargo-fuzz` target for every parser of untrusted input. The fuzz targets of `koma-ffmpeg` live in
`fuzz/`, a workspace of its own outside the gated one, and need `libfuzzer-sys`, the crate `cargo-fuzz` builds
targets with. Checked in the published crate sources of `libfuzzer-sys` 0.4.13 on 2026-12-11:
- Its `Cargo.toml` declares `license = "(MIT OR Apache-2.0) AND NCSA"`. Its README says: "All files in the
  `libfuzzer` directory are licensed NCSA. Everything else is dual-licensed Apache 2.0 and MIT." That directory is
  LLVM's libFuzzer runtime, vendored from `llvm/llvm-project` at a commit pinned in the crate's
  `update-libfuzzer.sh`, and compiled into every fuzz target by the crate's build script.
- The vendored source files themselves carry LLVM's current header, `SPDX-License-Identifier: Apache-2.0 WITH
  LLVM-exception`. LLVM's licence file (https://llvm.org/LICENSE.txt, checked 2026-12-11) holds that licence and,
  as the "Legacy LLVM License", the University of Illinois/NCSA Open Source License. `cargo deny` reads the crate's
  declared expression, so it sees NCSA.
- NCSA (SPDX `NCSA`) is OSI-approved (https://opensource.org/license/uoi-ncsa-php, checked 2026-12-11). It is
  permissive and MIT-like: keep the copyright notice, the conditions and the disclaimer (in the documentation for
  binary redistributions), and do not use the contributors' names to endorse derived products. It is compatible
  with Koma's MIT source.
- NCSA is not in ADR-0010's list of allowed licences, so `cargo deny --manifest-path fuzz/Cargo.toml check licenses`
  fails without an exception. The commit gate's `cargo deny` does not see `fuzz/`, but every dependency must pass
  the licence check (AGENTS.md §1.8 and §3).

## Decision
- `deny.toml` gets a licence exception for `NCSA` limited to `libfuzzer-sys`:
  `{ crate = "libfuzzer-sys", allow = ["NCSA"] }`. It admits the crate for the fuzz workspace only: the fuzz binaries
  are built locally and in the scheduled CI job, and are never shipped, packaged or released.
- A crate in Koma's shipped workspace that brings NCSA code needs its own decision; this exception does not extend to
  it. ADR-0010's list for shipped code is unchanged.

## Consequences
- `cargo deny --manifest-path fuzz/Cargo.toml check licenses` passes, so the fuzz workspace meets the same licence
  check as the rest of Koma.
- Nothing changes in Koma's binaries, notices or packaging: no NCSA code reaches them.

## Alternatives considered
- Allowing `NCSA` globally in `deny.toml`: admits it for shipped crates without a decision about their notices.
- Leaving `fuzz/` unchecked and documenting the failure: a licence admitted by a note, not by a decision.
- Fuzzing without `libfuzzer-sys` (for example `afl.rs`, or a hand-written libFuzzer binding): `cargo-fuzz`, which the
  step 3 design and ADR-0026 name, builds on `libfuzzer-sys`.
