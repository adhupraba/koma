# ADR-0045: GPU code is tested against a reference and counts toward coverage

- **Status:** Accepted
- **Date:** 2026-12-13
- **Proposed by:** Claude · **Approval:** project owner approved the step 5 design 2026-12-13
- **Related:** refines [ADR-0008](0008-testing-and-coverage.md) (its line "Integration tests (real FFmpeg, sample media, GPU)
  ... don't count toward unit coverage"); [step 5 design §5.7](../superpowers/specs/2026-12-13-koma-render-step5-design.md)

## Context
`koma-render` draws decoded video with WGSL shaders: colour conversion, transfer curves, tone mapping, gamut mapping and
scaling. Neither cargo-llvm-cov nor cargo-mutants can see inside a shader, and the Rust files that create the textures,
bind groups and passes have little logic of their own, so a test that never runs them leaves both gates blind to the
code that decides how the picture looks. ADR-0008 and the testing strategy placed GPU tests outside unit coverage and
compared shader output with golden images, which hide errors that are small but systematic (a wrong coefficient is
hidden by a tolerance chosen to fit the image).

Whether the GitHub-hosted runners offer an adapter was unknown. The probe ran on 2026-12-13 in a throwaway pull request
(#41) that was closed unmerged (wgpu 30.0.2): on each runner it created a device, wrote an `R16Uint` texture, read it with
`textureLoad` in a fragment shader, rendered into `Rgba16Float` and `Rgba8Unorm` and copied the result back.

| Runner | Adapter (backend, type) | Result |
|---|---|---|
| ubuntu-latest, with `mesa-vulkan-drivers` | llvmpipe (LLVM 22.1.2) on Mesa 26.2.4 (Vulkan, Cpu) | ok; read-back exact |
| windows-latest | Microsoft Basic Render Driver, WARP (Dx12, Cpu) | ok; read-back exact |
| macos-latest | Apple Paravirtual device (Metal, IntegratedGpu) | ok; read-back exact |
| owner's laptop | AMD 780M and RTX 4060 (Vulkan), llvmpipe | ok; the GL adapter failed ("Parent device is lost") |

## Decision
- A GPU test uploads a synthetic frame, draws, reads the result back and compares it with a CPU reference of the same
  math in `f64` (a test-support module), within a stated tolerance. There are no golden images: the scalers
  (bilinear and Catmull-Rom have a closed form) are compared with the same reference.
- Every branch and every curve in a shader has such a test. A shader change without one is a defect.
- GPU tests count toward the line and region coverage of the Rust files that drive the GPU, and the mutation gate runs
  them, so mutants of those files are judged by them. Only the GPU-setup file (instance, adapter, device) is a humble
  object listed in the coverage exclusions.
- GPU tests run in the gate on all three operating systems: lavapipe on Linux, WARP on Windows, and the Metal adapter of
  the macOS runner. A GPU test fails, and never skips, when no adapter exists. There is no macOS exception. This rule
  binds the tests only: the planned CPU rendering through a software GPU (see Deferred findings in `docs/progress.md`)
  changes the product path, not the tests.
- The test device is the first adapter of the primary backends (`Backends::PRIMARY`: Vulkan, Metal, Dx12), because Mesa
  machines also list a GL adapter, which failed on the owner's laptop.
- Linux CI installs lavapipe (`mesa-vulkan-drivers`); plan task 9 adds that step to the workflows.

## Consequences
- Shader errors are caught by the same gates as Rust errors, with the reference math written independently from the standards.
- The gate and the mutation run need an adapter, so a contributor's machine needs a GPU or a software Vulkan driver.
- The mutation gate runs tests with cargo-nextest, one process per test ([ADR-0042](0042-mutation-tests-with-nextest.md)),
  so a shared device helps only `cargo test` and coverage: every GPU test in a test binary shares one device, created once
  in the test-support module. Under mutants each GPU test pays device creation, so GPU tests stay few and coarse (one test
  checks many cases) to keep the mutation gate within its per-shard budget, macOS having the least slack. Measured on
  `macos-latest` in PR #47 (`mutants / macos`, 2026-12-14): device creation on `Apple Paravirtual device` took 270.0 ms
  per test process. The paravirtual Metal device also lacks stage-boundary counter sampling (`TIMESTAMP_QUERY`), so GPU
  timestamp-query tests run on Linux (`llvmpipe`) and Windows (`WARP`) while `draw_timed` and `pass_timestamps` wiring is
  tested on all three hosts.
- The testing strategy replaces its "Golden image" layer with "GPU reference" and states the shader rule.
