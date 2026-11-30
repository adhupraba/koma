# Testing strategy

Implements [ADR-0008](../adr/0008-testing-and-coverage.md). Owner requirement: 100% **functional**
unit coverage from the first commit; exclusions only for genuinely untestable code, never as a shortcut.

## 1. Principles
1. **Behaviour first.** Write the failing test for a behaviour, then the code. Test names describe
   behaviour: `seeking_past_end_clamps_to_duration`, not `test_seek_2`.
2. **Humble objects.** Anything touching FFI, OS, GPU, network, filesystem or clocks is split into
   pure logic (fully unit-tested) and a thin adapter with no branching. Inject time, IO and randomness.
3. **Fakes over mocks.** Hand-written fakes implementing the `koma-core` traits; no mocking frameworks
   unless a fake is impractical.
4. **Assert outcomes,** not call sequences, except where the sequence *is* the behaviour (e.g. state machine
   transitions, IEC 61937 framing).
5. **Deterministic.** No sleeps, no real network, no wall-clock in unit tests.

## 2. Gates (run by `cargo xtask ci` before every commit; repeated in CI)
| Gate | Tool | Pass condition |
|---|---|---|
| Format | `cargo fmt --check` | clean |
| Lint | `cargo clippy --all-targets -- -D warnings` | clean (workspace lint config) |
| Unit tests | `cargo test --workspace` (or `cargo nextest`) | all pass |
| Coverage | `cargo llvm-cov` | 100% lines and regions, excluding only listed files |
| Mutation | `cargo mutants --in-diff` (changed code); full run scheduled | 0 missed mutants (timeouts investigated) |
| Exclusions | `cargo xtask check-exclusions` | exclusion regex ≡ [coverage-exclusions.md](coverage-exclusions.md) |
| Tokens | `cargo xtask lint-tokens` | no colour/length/duration literals outside `ui/theme/` |
| Licenses/advisories | `cargo deny check` | pass ([ADR-0010](../adr/0010-licensing-policy.md)) |
| Docs | `cargo xtask check-docs` | every crate has README; ADR index up to date; links resolve |

Branch coverage in `cargo llvm-cov` requires nightly; the CI may add a nightly branch-coverage report,
but the blocking gates run on the pinned stable toolchain.

## 3. Test layers
| Layer | Where | Counts toward unit coverage |
|---|---|---|
| Unit | `#[cfg(test)]` modules and `tests/` per crate, no IO | yes |
| UI component | Slint testing backend (headless, `mock_elapsed_time`, `ElementHandle` queries by accessible label) | yes (view-models + component logic) |
| Property | `proptest` for parsers (filename, subtitles, IEC 61937 framing, segment-time mapping) | yes |
| Snapshot | `insta` for parser outputs and generated data | yes |
| Golden image | wgpu shaders rendered on a software adapter, compared with tolerance | no (integration) |
| Integration | real FFmpeg + [sample media](sample-media.md); real SQLite file; wiremock HTTP | no |
| Performance | criterion benches; S2 benchmark scene; frame-time traces (Tracy) | no |
| Manual | owner hardware matrix ([hardware-matrix.md](hardware-matrix.md)) per release | no |

## 4. What "untestable" means here
Generated code (Slint compiler output in `OUT_DIR`, bindgen bindings) is excluded by path and listed in the
exclusions file. Spike code is outside the workspace and the gates ([ADR-0022](../adr/0022-spikes-outside-the-gated-workspace.md)).
Platform-specific code must also be covered: CI runs the gates on Windows, macOS and Linux; real-hardware
checks follow the [hardware matrix](hardware-matrix.md).

Allowed exclusions: `main.rs` wiring; `extern "C"` shims and the minimal glue around them; OS-API calls
whose only logic is parameter passing; GPU surface creation. **Not** allowed: anything with `if`/`match`/
loops deciding behaviour, parsing, state, timing, error mapping — move that logic out and test it.
