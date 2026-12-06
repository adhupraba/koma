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
| Unit tests | run by the coverage gate (`cargo llvm-cov`); doc tests by `cargo test --workspace --doc` | all pass |
| Coverage | `cargo llvm-cov` | 100% lines and regions of the code compiled on each OS, excluding only listed files |
| Mutation | `cargo mutants --in-diff <file>` on the diff of the change against `HEAD`, written by `xtask`, within a time budget (10 min **[Call]**); full run scheduled | 0 missed mutants (timeouts investigated) |
| Exclusions | `cargo xtask check-exclusions` | every row of [coverage-exclusions.md](coverage-exclusions.md) has a path, a reason and a date and matches a file; the coverage regex and the mutation excludes are generated from it |
| Tokens | `cargo xtask lint-tokens` | no colour/length/duration literals outside `ui/theme/` |
| Licenses/advisories | `cargo deny check` | pass ([ADR-0010](../adr/0010-licensing-policy.md)) |
| Docs | `cargo xtask check-docs` | every crate has README; ADR index up to date; links resolve |

Branch coverage in `cargo llvm-cov` requires nightly; the CI may add a nightly branch-coverage report,
but the blocking gates run on the pinned stable toolchain.

`cargo xtask ci` runs the gates in this order and stops at the first failure: fmt, clippy, check-exclusions,
lint-tokens, check-docs, deny, coverage, doc tests, mutants. Doc tests run on their own because `cargo llvm-cov`
measures them only on nightly. cargo-mutants copies only files git does not ignore (`.cargo/mutants.toml`), so
`spikes/` and its build output stay out of its scratch tree. The mutation gate tests the diff from the merge base of `--base` (default `HEAD`;
CI passes the pull request's base branch) to the working tree: untracked `.rs` files fail the gate, so stage new
files first; a diff without Rust files skips it; a run over 10 minutes fails, meaning the change should be split.
`cargo xtask mutants-full` tests the whole workspace without the budget on a weekly schedule.

## 3. Test layers
| Layer | Where | Counts toward unit coverage | When |
|---|---|---|---|
| Unit | `#[cfg(test)]` modules and `tests/` per crate, no IO | yes | every commit |
| UI component | Slint testing backend (headless, `mock_elapsed_time`, `ElementHandle` queries by accessible label, motion preference for reduced motion) | yes (view-models + component logic; `.slint` files hold no decision logic) | every commit |
| Property | `proptest` for parsers (filename, subtitles, IEC 61937 framing, segment-time mapping) | yes | every commit |
| Snapshot | `insta` for parser outputs and generated data; golden files for IEC 61937 bursts, compared byte for byte with committed fixtures made by FFmpeg's `spdif` muxer ([ADR-0037](../adr/0037-linux-audio-output-and-iec61937-packer.md)) | yes | every commit |
| Pseudo-localisation | UI tests in a lengthened, accented test locale ([i18n](../i18n.md)) | yes | every commit |
| Fuzz | `cargo-fuzz` target per parser of untrusted input ([ADR-0026](../adr/0026-security-model.md)) | no | scheduled (nightly toolchain) |
| Golden image | wgpu shaders rendered on a software adapter, compared with tolerance | no (integration) | every commit in CI |
| Integration | real FFmpeg + [sample media](sample-media.md); real SQLite files, including migrations from a fixture of every released schema; wiremock HTTP | no | every commit in CI; gates releases |
| End-to-end | launch → open → play → seek → stop → quit, with software decoding on hosted runners | no | every commit in CI; gates releases |
| Performance | criterion benches; S2 scenario; frame-time traces (Tracy); [budgets](performance.md) | no | scheduled and per release |
| Soak | hours of playback and a 10,000-file scan, watching memory and handles | no | per release |
| A/V sync | measured offset between audio and video on the hardware matrix | no | per release |
| Installer | install, upgrade and uninstall on each OS | no | per release |
| Accessibility | screen-reader pass ([accessibility](../accessibility.md)) | no | per release |
| Manual | owner hardware matrix ([hardware-matrix.md](hardware-matrix.md)) | no | per release |

## 4. What "untestable" means here
Generated code (Slint compiler output in `OUT_DIR`, bindgen bindings) is excluded by path and listed in the
exclusions file. Spike code is outside the workspace and the gates ([ADR-0022](../adr/0022-spikes-outside-the-gated-workspace.md)).
Platform-specific code must also be covered: CI runs the gates on Windows, macOS and Linux; real-hardware
checks follow the [hardware matrix](hardware-matrix.md).

Allowed exclusions: `main.rs` wiring; `extern "C"` shims and the minimal glue around them; OS-API calls
whose only logic is parameter passing; GPU surface creation. **Not** allowed: anything with `if`/`match`/
loops deciding behaviour, parsing, state, timing, error mapping — move that logic out and test it.
`.slint` files are not measured by llvm-cov, so they hold no decision logic beyond binding view-model properties.
Exclusions are per file on stable Rust, so every humble object lives in its own file.

## 5. Test data and determinism
- **Sample media:** public samples are not committed; a script downloads them with SHA-256 checksums and CI caches
  them. Each sample's source and licence are recorded in [sample-media.md](sample-media.md).
- **Golden images:** small PNGs in the repository (binary per `.gitattributes`), one baseline set per software
  adapter (lavapipe, WARP), compared with a per-pixel and mean tolerance **[Call]**; baselines change only through
  an `xtask` command and are reviewed like code.
- **Flaky tests:** unit tests are never retried. A flaky integration test is quarantined with an issue and fixed or
  removed within a week **[Call]**.
