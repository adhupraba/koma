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
| Mutation | `cargo mutants --in-diff <file>` on the diff of the change against `HEAD`, written by `xtask`, within a time budget (10 min **[Call]**, per shard in CI); full run scheduled | 0 missed and 0 timed-out mutants; every unviable mutant rejected by rustc ([ADR-0043](../adr/0043-mutation-gate-checks-unviable-builds.md)) |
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
In CI the mutants are split in two shards ([ADR-0041](../adr/0041-mutation-gate-shards.md)): `gate / <os>` runs
`cargo xtask ci --shard 0/2` and `mutants / <os>` runs `cargo xtask mutants --shard 1/2` (the mutation gate alone);
the budget holds for each shard. Shards take every second mutant (`--sharding round-robin`), and an empty shard passes.
A change that fits CI may exceed the budget locally on a slower machine; `cargo xtask ci --shard 0/2` followed by
`cargo xtask mutants --shard 1/2` then passes the gate as well.
cargo-mutants runs each mutant's tests with cargo-nextest and its `mutants` profile in `.config/nextest.toml`
([ADR-0042](../adr/0042-mutation-tests-with-nextest.md)): the run stops at the first failing test and stops the tests
still running; doc tests and examples are not built per mutant (the gate builds them once). A mutant that only a
doc test kills is therefore missed; cover that behaviour with a unit test. Each test runs in its own process.
A run fails when a mutant did not build and no line of its log starts with `error: could not compile` (ADR-0043): that means broken
cargo-mutants settings, which would otherwise pass without testing anything.
`cargo xtask mutants-full` tests the whole workspace without the budget on a weekly schedule. A timed-out mutant fails
the gate like a missed one, so tests bound every loop that a mutant could make endless.

Four settings keep the mutation gate inside its budget on the slower runners (measured 2026-12-12):
- `CARGO_INCREMENTAL=1` in `ci.yml` and `scheduled.yml`: `rust-cache` turns incremental builds off, which made the
  gate take 53 s instead of 29 s for 52 mutants of `koma-ffmpeg` (Linux, three cores).
- `CARGO_TARGET_DIR` in `ci.yml`: cargo-mutants builds in a temporary copy of the tree; with the checkout's `target/`
  it reuses the dependencies the earlier gates compiled. On macOS the baseline build took 55 to 340 s without
  this, and 82 s with it (2 s on Linux, 1 s on Windows), although the earlier gates compiled the same crates in 7 to
  21 s; what else slows it there is unknown **[Verify]** (V-86). The last mutant's build stays in the folder, and a
  later `cargo` command can take it for the real one. So never set this on a development machine, and run no build or
  test after the mutation gate.
- `[profile.dev.build-override] debug = false` in the root `Cargo.toml`: `--workspace` and `--package` builds share
  one build of bindgen and the FFmpeg bindings.
- `opt-level = 1` for `koma-audio` with `lto = "off"` in the dev profile, also in the root `Cargo.toml`: its sample loops are slow
  unoptimised, and with link-time optimisation a small change rebuilds the whole crate. For 236 mutants the macOS gate
  took 774 s before, 802 s with the first setting alone, and 424 s with both. Overflow checks and debug assertions stay on.

## 3. Test layers
| Layer | Where | Counts toward unit coverage | When |
|---|---|---|---|
| Unit | `#[cfg(test)]` modules and `tests/` per crate, no IO | yes | every commit |
| UI component | Slint testing backend (headless, `mock_elapsed_time`, `ElementHandle` queries by accessible label, motion preference for reduced motion) | yes (view-models + component logic; `.slint` files hold no decision logic) | every commit |
| Property | `proptest` for parsers (filename, subtitles, IEC 61937 framing, segment-time mapping) | yes | every commit |
| Snapshot | `insta` for parser outputs and generated data; golden files for IEC 61937 bursts, compared byte for byte with committed fixtures made by FFmpeg's `spdif` muxer ([ADR-0037](../adr/0037-linux-audio-output-and-iec61937-packer.md)) | yes | every commit |
| Pseudo-localisation | UI tests in a lengthened, accented test locale ([i18n](../i18n.md)) | yes | every commit |
| FFmpeg wrapper | `koma-ffmpeg` unit tests against the pinned FFmpeg build (`cargo xtask ffmpeg build`), reading the generated clips of `crates/koma-ffmpeg/tests/media/` ([sample media](sample-media.md)) from memory through fake `RandomAccess` sources; the FFI rules of §4 apply | yes | every commit |
| Fuzz | `cargo-fuzz` target per parser of untrusted input ([ADR-0026](../adr/0026-security-model.md)), in [`fuzz/`](../../fuzz/README.md), a workspace outside the gates: `demux` and `probe_mapping` for `koma-ffmpeg`, seeded with the test clips; FFmpeg's C code is not instrumented (fuzzed upstream). A crash becomes a regression test in the crate | no | weekly, 10 minutes per target (`scheduled.yml`, dated nightly toolchain) |
| GPU reference | wgpu shaders and the Rust that drives them, run on a real adapter (lavapipe, WARP, Metal, or the GPU), read back and compared with an `f64` CPU reference ([ADR-0045](../adr/0045-gpu-code-tested-against-a-reference.md)) | yes | every commit |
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
whose only logic is parameter passing; GPU setup: instance, adapter, device and surface creation. **Not** allowed: anything with `if`/`match`/
loops deciding behaviour, parsing, state, timing, error mapping — move that logic out and test it.
`.slint` files are not measured by llvm-cov, so they hold no decision logic beyond binding view-model properties.
Exclusions are per file on stable Rust, so every humble object lives in its own file.

Shader code is measured by neither llvm-cov nor cargo-mutants, so ([ADR-0045](../adr/0045-gpu-code-tested-against-a-reference.md))
every branch and curve in a shader has a GPU test that compares the read-back output with the `f64` reference, and these
tests count toward the coverage of the Rust files that drive the GPU and run in the mutation gate. They fail, never skip,
when no adapter exists. Only the GPU-setup file is a humble object.

`koma-ffmpeg` excludes only its build script: its FFI code is covered by tests against the real FFmpeg build, under four rules
(checked 2026-12-10 with Rust 1.95.0, cargo-llvm-cov 0.8.7 and cargo-mutants 27.1.0):
1. `ffmpeg-sys-next` generates Rust enums, and a C value outside their variants read as one is undefined behaviour.
   Colour fields of `AVCodecParameters` and `AVFrame` (file data; Matroska does not range-check them) are read raw,
   as `ptr::addr_of!(..).cast::<u32>().read()`; `av_channel_layout_channel_from_index` is never called (it returns
   `AV_CHAN_AMBISONIC_BASE + n`). C structs the bindings lack (side data payloads) are mirrored as `#[repr(C)]`
   integer-only types and read by prefix with `read_unaligned` through the `Plain` marker trait.
2. A `?` or `if` whose error side no test takes leaves an uncovered region; an `and_then`/`map` chain does not.
   Calls tests cannot make fail (allocations, parameter copies) go through `guard::non_null`/`guard::present` in
   combinator chains; every other `?` has a test for its error side.
3. cargo-mutants skips `unsafe fn` but mutates `Drop::drop`. Callbacks are `unsafe extern "C" fn` shims holding only
   `guard::guarded(fallback, || state.method(..))`, with the logic in pure, tested code. The AVIO read callback also
   copies the bytes read, so the count FFmpeg trusts always matches what was written. Owners of FFmpeg allocations
   call `live::opened()`/`live::closed()` (a test-only thread-local count) when built and dropped, and a test per
   owner checks that the count returns to its start.
4. Every FFmpeg allocation is wrapped in its owner at once, so error paths need no cleanup. The format context drops
   before the AVIO context, which drops before the boxed `IoState` and `Interrupt`.

## 5. Test data and determinism
- **Sample media:** public samples are not committed; a script downloads them with SHA-256 checksums and CI caches
  them. Each sample's source and licence are recorded in [sample-media.md](sample-media.md).
- **GPU reference:** no golden images and no baselines. Every GPU test, the scalers included, compares the read-back
  output with the `f64` reference of the same math, with a per-channel and mean tolerance **[Call]**.
- **Flaky tests:** unit tests are never retried. A flaky integration test is quarantined with an issue and fixed or
  removed within a week **[Call]**.
