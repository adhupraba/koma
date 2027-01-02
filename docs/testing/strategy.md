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
| Mutation | `cargo mutants --in-diff <file>` on the diff of the change against `HEAD`, written by `xtask`, within a time budget (15 min **[Call]**, per shard in CI; [ADR-0050](../adr/0050-mutation-budget-900-s-and-in-place-ci.md)); full run scheduled | 0 missed and 0 timed-out mutants; the log of every caught mutant shows a failed test or a test binary that ended abnormally ([ADR-0054](../adr/0054-cargo-test-with-fail-fast-for-every-mutant.md)); every unviable mutant rejected by rustc ([ADR-0043](../adr/0043-mutation-gate-checks-unviable-builds.md)) |
| Exclusions | `cargo xtask check-exclusions` | every row of [coverage-exclusions.md](coverage-exclusions.md) has a path, a reason and a date and matches a file; the coverage regex and the mutation excludes are generated from it |
| Tokens | `cargo xtask lint-tokens` | no colour/length/duration literals outside `ui/theme/` |
| Shared features | `cargo xtask check-features` | every entry of [`koma-features`](../../crates/koma-features/README.md) is a version that another package depends on ([ADR-0055](../adr/0055-shared-test-build.md)) |
| Files of one system | `cargo xtask check-os-files` | every `linux.rs`, `macos.rs` and `windows.rs` is declared below the matching `#[cfg(target_os = "…")]` ([ADR-0061](../adr/0061-mutants-of-other-systems-left-out.md)) |
| Licenses/advisories | `cargo deny check` | pass ([ADR-0010](../adr/0010-licensing-policy.md)) |
| Docs | `cargo xtask check-docs` | every crate has README; ADR index up to date; links resolve |

Branch coverage in `cargo llvm-cov` requires nightly; the CI may add a nightly branch-coverage report,
but the blocking gates run on the pinned stable toolchain.

`cargo xtask ci` runs the gates in this order and stops at the first failure: fmt, clippy, check-exclusions,
lint-tokens, check-docs, check-identity, check-features, check-os-files, deny, coverage, doc tests, mutants. Doc tests run on their own because `cargo llvm-cov`
measures them only on nightly. In its default copy mode (local runs), cargo-mutants copies only files git does not
ignore (`.cargo/mutants.toml`), so `spikes/` and its build output stay out of its scratch tree; CI runs in place in a
checkout that contains only tracked files. Local mutants of `ci`, `mutants` and `windows` are built with no debug
information ([ADR-0078](../adr/0078-local-mutation-runs-write-less.md)). The mutation gate tests the diff from the merge base of `--base` (default `HEAD`;
CI passes the pull request's base branch) to the working tree: untracked `.rs` files fail the gate, so stage new
files first; a diff without Rust files skips it; a run over 15 minutes fails, meaning the change should be split.
In CI the mutants are split in two shards ([ADR-0050](../adr/0050-mutation-budget-900-s-and-in-place-ci.md),
keeping the shards of [ADR-0041](../adr/0041-mutation-gate-shards.md)): `gate / <label>` runs
`cargo xtask ci --shard 0/2` and `mutants / <label>` runs `cargo xtask mutants --shard 1/2` (the mutation gate alone),
on `linux-x64` and `windows-x64` only; the budget holds for each shard. Shards take every second mutant
(`--sharding round-robin`), and an empty shard passes. A change that fits CI may exceed the budget locally on a slower
machine on those systems; `cargo xtask ci --shard 0/2` followed by `cargo xtask mutants --shard 1/2` then passes the
gate as well.
The arm64 gate jobs (`gate / linux-arm64`, `gate / windows-arm64`) run `cargo xtask ci --no-mutants`: every gate
except mutation testing, with no `[skipped]` line. There are no arm64 mutants jobs and no arm64 mutation budget.
The Windows arm64 gate sets `RUSTFLAGS=-C linker=rust-lld` because Microsoft `link.exe` on ARM64 pads `.lprfn`
sections and produces empty `.profraw` symbol names; `rust-lld` wrote readable profiles and the gate passed in run
52979423655 (2026-12-31, 12m46s; [LLVM #243922](https://github.com/llvm/llvm-project/issues/243922), V-138 closed).
x86_64 and Linux arm64 keep the default linker.
The package jobs cover four OS/architecture combinations in pull-request CI (`package / linux-x64`,
`package / linux-arm64`, `package / windows-x64`, `package / windows-arm64`); release CI also packages macOS
(`package / macos`), five package jobs in all. macOS is off in pull-request CI by owner request
([ADR-0077](../adr/0077-linux-and-windows-arm64-support.md), [progress](../progress.md)). Arm64 Linux and Windows
stay best effort: CI proves compilation, gates, packaging and `--check-runtime`, without owner hardware
validation.
CI passes `--in-place` to both shards ([ADR-0050](../adr/0050-mutation-budget-900-s-and-in-place-ci.md)), so
cargo-mutants tests mutants directly in the checkout and restores each file after its scenario. Local runs keep the
default copy mode, because a forced interruption in-place could leave tracked files mutated. In-place runs must not be
followed by a cargo build or test in the same job: the last mutant's build stays in the shared target folder.
cargo-mutants runs each mutant's tests with `cargo test`, one process per test binary, for every crate
([ADR-0054](../adr/0054-cargo-test-with-fail-fast-for-every-mutant.md)); doc tests and examples are not built per mutant
(the gate builds them once). A mutant that only a doc test kills is therefore missed; cover that behaviour with a unit
test. `xtask` passes libtest `--fail-fast`, so a binary stops at its first failing test without waiting for the tests
still running. The pinned stable toolchain accepts that unstable flag only when `RUSTC_BOOTSTRAP` is set, so `xtask`
starts each test binary through a copy of itself (`cargo xtask test-runner`) that sets the variable for the test process
alone, never for cargo, rustc or build scripts. It kills a binary once it has printed the summary of a failed run, and
says how a binary exited that failed without one. A run fails when the log of a caught mutant holds neither line, so
that a test binary that cannot run does not count as a failed test.
To catch a mutant early, the runner runs the tests of the mutated file's module first and, if they pass, all the
others ([ADR-0056](../adr/0056-mutated-module-tests-first.md)). Every `tests` module must pass on its own, and all
other tests must pass without it: a test that relies on another module's state makes mutants count as caught.
A run also fails when a mutant did not build and its log shows a linker failure, or no line of it starts with
`error: could not compile` (ADR-0043): that means broken
cargo-mutants settings, which would otherwise pass without testing anything.
Files that only one system compiles are named `linux.rs`, `macos.rs` or `windows.rs`; `xtask` leaves out those of the
other systems, because cargo-mutants does not read `cfg` and would report their mutants as missed
([ADR-0061](../adr/0061-mutants-of-other-systems-left-out.md)).
`cargo xtask mutants-full` tests the whole workspace without the budget on a weekly schedule, on Ubuntu only: `windows.rs` and `macos.rs` get no full run. The schedule runs it as six jobs, `--shard 0/6` to `5/6`, because one job no longer
finished in 180 minutes; a failing shard does not cancel the others ([ADR-0067](../adr/0067-weekly-mutation-run-in-six-shards.md)). A timed-out mutant fails
the gate like a missed one, so tests bound every loop that a mutant could make endless.

Settings that keep the mutation gate inside its budget on the slower runners:
- `CARGO_INCREMENTAL=1` in `ci.yml` and `scheduled.yml`: `rust-cache` turns incremental builds off, which made the
  gate take 53 s instead of 29 s for 52 mutants of `koma-ffmpeg` (Linux, three cores).
- `CARGO_TARGET_DIR` in `ci.yml` and `--in-place` for CI's mutation jobs: cargo-mutants runs in the checkout's real
  path, so the shared `target/` artifacts match instead of being rebuilt under a scratch path. On macOS the baseline
  build took 55 to 340 s before the shared folder and 82 s with it (2 s on Linux, 1 s on Windows); what else slows it
  there is tracked by V-86 and is being re-measured with in-place runs. The last mutant's build stays in the folder,
  and a later `cargo` command can take it for the real one. So use it only in CI's throwaway checkout with
  `--in-place`, and run no build or test after the mutation gate.
- `[profile.dev.build-override] debug = false` in the root `Cargo.toml`: `--workspace` and `--package` builds share
  one build of bindgen and the FFmpeg bindings.
- `cargo test` with `--fail-fast` for every crate ([ADR-0054](../adr/0054-cargo-test-with-fail-fast-for-every-mutant.md)):
  cargo-nextest started one process per test, which cost process startup, FFmpeg loading and, for GPU tests, a new device
  each time. Local Linux samples of 776 mutants of four crates took 937 s instead of 1592 s, with the same outcomes
  (2026-12-22).
- `opt-level = 1` for `koma-audio` with `lto = "off"` in the dev profile, also in the root `Cargo.toml`: its sample loops are slow
  unoptimised, and with link-time optimisation a small change rebuilds the whole crate. For 236 mutants the macOS gate
  took 774 s before, 802 s with the first setting alone, and 424 s with both. Overflow checks and debug assertions stay on.
- `opt-level = 1` for `naga`, `wgpu-core`, `wgpu-hal` and `koma-render`: the GPU tests spend their time in shader
  translation, wgpu's checks and the `f64` reference.
- `[profile.dev.package."*"] debug = false`: dependencies carry no debug information, which makes `target/`, the CI
  cache and the links smaller; backtraces name their functions without file and line.
- `koma-features`, a crate without code that every crate has as a dev-dependency: a `--package` test build resolves the
  same third-party features as a `--workspace` one and reuses what it built ([ADR-0055](../adr/0055-shared-test-build.md)).
  Check it after changing dependencies as its [README](../../crates/koma-features/README.md) says. Because it hides a
  feature that a crate forgot to ask for, the weekly workflow also checks each crate on its own.
  [ADR-0055](../adr/0055-shared-test-build.md) has the measurements of these three.

## 3. Test layers
| Layer | Where | Counts toward unit coverage | When |
|---|---|---|---|
| Unit | `#[cfg(test)]` modules and `tests/` per crate, no IO | yes | every commit |
| UI component | Slint testing backend (headless, `mock_elapsed_time`, `ElementHandle` queries by accessible label, motion preference for reduced motion) | yes (view-models + component logic; `.slint` files hold no decision logic) | every commit |
| Property | `proptest` for parsers (filename, subtitles, IEC 61937 framing, segment-time mapping) | yes | every commit |
| Snapshot | `insta` for parser outputs and generated data; golden files for IEC 61937 bursts, compared byte for byte with committed fixtures made by FFmpeg's `spdif` muxer ([ADR-0037](../adr/0037-linux-audio-output-and-iec61937-packer.md)) | yes | every commit |
| Pseudo-localisation | UI tests in a lengthened, accented test locale ([i18n](../i18n.md)) | yes | every commit |
| FFmpeg wrapper | `koma-ffmpeg` unit tests against the pinned FFmpeg build (`cargo xtask ffmpeg build`), reading the generated clips of `crates/koma-ffmpeg/tests/media/` ([sample media](sample-media.md)) from memory through fake `RandomAccess` sources; the FFI rules of §4 apply | yes | every commit |
| Fuzz | `cargo-fuzz` target per parser of untrusted input ([ADR-0026](../adr/0026-security-model.md)), in [`fuzz/`](../../fuzz/README.md), a workspace outside the gates: `demux` and `probe_mapping` for `koma-ffmpeg`, seeded with the test clips, and the five step 6a parser targets (`subtitle_text`, `srt`, `webvtt`, `ttml`, `microdvd`) for `koma-subs`, seeded from the synthetic format fixtures (seven targets in all); 6b Task 9 adds `libass_script` and `libass_chunk` (nine in total), and step 8 `file_name` for `koma-library` (ten in total), and step 9 `nfo` for `koma-metadata` (eleven in total). The job runs `cargo xtask ffmpeg build` and `eval "$(cargo xtask ffmpeg env)"` because the fuzz workspace depends on `koma-ffmpeg`. FFmpeg's C code is not instrumented (fuzzed upstream). A crash becomes a regression test in the crate it is in | no | weekly, 10 minutes per target (`scheduled.yml`, dated nightly toolchain) |
| GPU reference | wgpu shaders and the Rust that drives them, run on a real adapter (lavapipe, WARP, Metal, or the GPU), read back and compared with an `f64` CPU reference ([ADR-0045](../adr/0045-gpu-code-tested-against-a-reference.md)) | yes | every commit |
| Integration | real FFmpeg + [sample media](sample-media.md); real SQLite files, including migrations from a fixture of every released schema; wiremock HTTP | no | every commit in CI; gates releases |
| End-to-end | launch → open → play → seek → stop → quit, with software decoding on hosted runners | no | every commit in CI; gates releases |
| Performance | benchmark programs (`examples/measure.rs`); S2 scenario; frame-time traces (Tracy); [budgets](performance.md) | no | scheduled and per release |
| Soak | hours of playback and a 10,000-file scan, watching memory and handles | no | per release |
| A/V sync | measured offset between audio and video on the hardware matrix | no | per release |
| Installer | install, upgrade and uninstall on each OS | no | per release |
| Accessibility | screen-reader pass ([accessibility](../accessibility.md)) | no | per release |
| Manual | owner hardware matrix ([hardware-matrix.md](hardware-matrix.md)) | no | per release |

CI runs the unit, integration, end-to-end and GPU-reference layers on Linux and Windows x86_64 and arm64, and the
package/installer checks on all four OS/architecture combinations in pull-request CI (release CI also packages
macOS, five package jobs); the arm64 gate jobs skip mutation testing and arm64 is not in the owner hardware matrix
([ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)). macOS is off in pull-request CI by owner request
([progress](../progress.md)).

### Checks for Windows and macOS on Linux
`cargo xtask windows --base origin/main` and `cargo xtask macos` find most failures of these systems before a push
([ADR-0069](../adr/0069-local-windows-and-macos-checks.md); set up once with `cargo xtask cross-setup`). They are an early
warning: they replace neither `cargo xtask ci` nor the checks in CI, and a failure can be Wine's rather than Koma's.

| Check | Windows (Wine) | macOS |
|---|---|---|
| clippy, whole workspace | yes | yes |
| Unit, integration and doc tests | yes, except `koma-render` and the tests in `xtask/src/cross/gaps.rs` | no |
| Mutants of the diff | yes, except in `koma-render` and the files those tests cover | no |
| Coverage, installers, GPU | no | no |

On the development laptop (2026-12-28, warm build folder) `windows` took 181 s before the mutants, then about 2 s per mutant, and
`macos` 20 s. These local checks remain x86_64 Windows and arm64 macOS only; arm64 Linux and Windows are tested on
their native CI runners ([ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)).

## 4. What "untestable" means here
Generated code (Slint compiler output in `OUT_DIR`, bindgen bindings) is excluded by path and listed in the
exclusions file. Spike code is outside the workspace and the gates ([ADR-0022](../adr/0022-spikes-outside-the-gated-workspace.md)).
Platform-specific code must also be covered: CI runs the gates on Linux and Windows x86_64 and arm64 (arm64 without
mutation testing, [ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)); macOS is off in pull-request CI by
owner request ([progress](../progress.md)); real-hardware checks follow the [hardware matrix](hardware-matrix.md).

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
