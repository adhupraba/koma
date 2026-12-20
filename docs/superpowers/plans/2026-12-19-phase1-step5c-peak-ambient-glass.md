# Dynamic Peak, Ambient Light and Glass Backdrop (Phase 1 Step 5c) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give `koma-render` a scene-by-scene tone-map peak for PQ content, an ambient-light glow in the letterbox bars and a blurred glass backdrop texture, and let the owner judge all three in `koma-viewer`.

**Architecture:** The convert pass becomes a compute shader that counts a 1024-bin PQ histogram and the 48 × 24 ambient partial sums while it converts (option 1b); the histogram is read back through a ring of three mappable buffers without waiting, and a pure Rust `peak::PeakTracker` decides the curve, which each draw writes through a `wgpu::util::StagingBelt` on its own encoder. The scale pass draws the glow from the 48 × 24 copy; three small passes reduce, blur and dither the target-size picture into a caller-owned quarter-size `Rgba8Unorm` glass texture.

**Tech Stack:** Rust 1.95.0 (edition 2024); `wgpu =30.0.2` (WGSL); Slint `~1.19.1` in `koma-viewer`; system `ffmpeg` with `libx265` only as a tool in `generate.sh`.

**Spec:** [step 5 design §7](../specs/2026-12-13-koma-render-step5-design.md#7-design-of-5c--dynamic-peak-ambient-light-and-the-glass-backdrop); [ADR-0025](../../adr/0025-video-and-ui-composition.md), [ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md), [ADR-0046](../../adr/0046-development-viewer-crate.md), [ADR-0050](../../adr/0050-mutation-budget-900-s-and-in-place-ci.md).

## Global Constraints
- Every decision is a pure Rust `f64` function with unit and mutation tests; GPU passes only count, average, filter and apply, and GPU tests compare read-back output with the `f64` reference in `testing.rs` on the first primary adapter, never skipped ([ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md)).
- No per-frame heap allocation in Koma's code; the UI thread never waits on the GPU (`PollType::Poll` only outside tests) and stays within 2 ms at p99.
- `koma-render` keeps no Slint or FFmpeg dependency, owns no target texture (the caller gives picture and glass textures), and has `#![deny(unsafe_code)]` with `unsafe` only in `interop`; `koma-player` and `koma-viewer` keep `#![forbid(unsafe_code)]`.
- Starting values, all named constants (spec §9 [Call]s): `HISTOGRAM_BINS = 1024` uniform in the PQ signal; `RING_SLOTS = 3`; `PEAK_PERCENTILE = 0.9999`; `CUT_LOW = 0.03` and `CUT_HIGH = 0.08` (difference of mean PQ signal); `RISE_PERIOD = 0.2 s`; `FALL_PERIOD = 1.0 s`; `MEAN_PERIOD = 0.5 s`; peak clamp `SDR_PEAK_NITS ..= 10_000.0` cd/m²; tile at least 64 × 64 pixels per workgroup; `AMBIENT_SIZE = (48, 24)`; glass kernel to 3 σ with σ clamped to 24 quarter-size pixels (`MAX_STORED_TAPS = 37`: centre plus 36 folded one-side pairs).
- HLG and SDR frames count nothing and keep their 5a curves; dynamic peak is for PQ only.
- The ambient levels (`ambient-subtle` 0.3, `ambient-balanced` 0.5, `ambient-vivid` 0.75, `ambient-max` 1.0) and the 24 px blur are theme tokens; `koma-viewer` keeps Rust copies, each commented with its token name, under the exception the owner approved on 2026-12-19 (spec §7.7). `koma-render` holds no level values.
- Privacy ([ADR-0028](../../adr/0028-diagnostics-without-telemetry.md)): no media names in errors, logs or the repository; the owner's own films are never named.
- Gates: 100 % line and region coverage, zero missed or unviable mutants, `cargo xtask ci --base origin/main` before every pull request; no new coverage exclusions.
- Commits follow AGENTS.md §6. Five pull requests, each well under about 70 mutants (macOS budget, [progress](../../progress.md#now)): **5c-1** (Tasks 1–2), **5c-2a** (Task 3) and **5c-2b** (Tasks 4–5; split on 2026-12-19 because Tasks 3 and 4 together gave about 113 mutants), **5c-3** (Task 6), **5c-4** (Task 7), **5c-5** (Tasks 8–9). Each pull request ends with the PR checkpoint below.
- **Split of 5c-4 (2026-12-20):** Windows, not macOS, sets the mutation budget for `koma-render` (its GPU tests run on a software adapter): 5c-3's 78 mutants gave Windows shards of 800 s and 1143 s. Task 7 (100 mutants) is therefore built in two pull requests: **5c-4a** holds the pure blur kernel `blur.rs` (about 59 mutants) and **5c-4b** the glass passes, checks and wiring (about 41).

## Review Focus
1. **A switch while paused:** pressing `A`, `D` or `G` on a paused picture must change the picture on the next draw, without a new frame (the viewer redraws on a settings change; per-draw uniforms). Tests: Task 3 (same frame drawn twice with different `ambient` and `dynamic_peak` gives different bytes) and Task 8 (`needs_draw` true on a settings change).
2. **A seek while readbacks are in flight:** counts from before a seek must not move the curve after it. Test: Task 4 (`stale_readback_after_discontinuity_is_dropped`).
3. **Switching from an HDR film to an SDR film and back:** SDR counts nothing, and the next HDR frames start from their own static peak. Test: Task 4 (`stream_change_resets_to_static_peak`).
4. **Resizing the window with glass shown:** a glass texture of the old size is refused before anything is recorded, and the viewer recreates both textures together. Tests: Task 7 (`glass_target_wrong_size_submits_nothing`) and Task 8 (window recreates both; covered by the pure `glass_size` call).
5. **Pictures smaller than the ambient copy (for example 1 × 1 or 40 × 20):** every cell still averages at least one pixel and nothing divides by zero. Test: Task 6 (`cell_bounds_cover_at_least_one_pixel_for_tiny_frames`).

## Files and Pull Request Batches

| PR | Tasks | Files |
|---|---|---|
| **5c-1** | 1–2 | `crates/koma-render/src/{lib.rs, peak.rs, readback.rs}`, `crates/koma-render/README.md`, `docs/progress.md`, this plan |
| **5c-2a**, **5c-2b** | 3; 4–5 | `crates/koma-render/src/{renderer.rs, uniforms.rs, textures.rs, staging.rs, stats.rs, testing.rs, interop/linux_shim.rs, shaders/convert.wgsl, shaders/convert_semi.wgsl}`, `crates/koma-render/examples/measure.rs`, `crates/koma-player/src/{frames.rs, player.rs}`, `crates/koma-player/README.md`, `crates/koma-viewer/src/window.rs`, `crates/koma-render/README.md`, `docs/{progress.md, testing/performance.md, verify-register.md}`, spec §9 |
| **5c-3** | 6 | `crates/koma-render/src/{ambient.rs, stats.rs, renderer.rs, textures.rs, uniforms.rs, testing.rs, shaders/convert.wgsl, shaders/convert_semi.wgsl, shaders/ambient_sum.wgsl, shaders/scale.wgsl}`, `crates/koma-render/README.md`, `docs/progress.md` |
| **5c-4** | 7 | `crates/koma-render/src/{blur.rs, glass.rs, renderer.rs, frame.rs, testing.rs, shaders/glass.wgsl}`, `crates/koma-render/README.md`, `docs/progress.md` |
| **5c-5** | 8–9 | `crates/koma-viewer/{src/viewer.rs, src/window.rs, ui/viewer.slint, README.md}`, `crates/koma-render/examples/measure.rs`, `crates/koma-ffmpeg/tests/media/{generate.sh, generated.txt}`, `docs/{testing/sample-media.md, testing/performance.md, progress.md, roadmap.md, verify-register.md}`, spec §9 |

### PR checkpoint (end of each pull request)
- [ ] Stage new `.rs` files, run `cargo xtask ci --base origin/main` with `TMPDIR` on disk; every line `[ok]` (mutants counted per shard and noted).
- [ ] Update `docs/progress.md` (Now, In flight, deferred findings), the touched crate READMEs and this plan's checkboxes.
- [ ] Open the pull request with the template and the gate output; record an independent whole-branch review as a PR comment; squash-merge when the ten checks are green.

---

### Task 1: Peak tracker `peak` (PR 5c-1)

**Files:**
- Create: `crates/koma-render/src/peak.rs`
- Modify: `crates/koma-render/src/lib.rs` (add `pub mod peak;`)

**Interfaces:**
- Consumes: `tonemap::SDR_PEAK_NITS`, `transfer::to_linear(Transfer::Pq, v)`.
- Produces:
  - `pub const HISTOGRAM_BINS: usize = 1024;`
  - `pub struct FrameStats { pub peak_nits: f64, pub mean_pq: f64 }` and `impl FrameStats { pub fn from_histogram(counts: &[u32; HISTOGRAM_BINS]) -> Option<FrameStats> }`
  - `pub struct PeakTracker` with `pub fn new(static_peak: f64) -> Self`, `pub fn reset(&mut self, static_peak: f64)`, `pub fn update(&mut self, stats: FrameStats, elapsed: Duration)`, `pub fn peak(&self) -> f64`, `pub fn generation(&self) -> u32`.

- [x] **Step 1: Write the failing tests** (in `peak.rs`'s test module)
  - `percentile_ignores_the_brightest_hundredth_of_a_percent`: 1 000 000 counts in bin 300 and 99 in bin 900 → `peak_nits == to_linear(Pq, 301.0 / 1024.0)` (upper edge of bin 300); with 101 in bin 900 → upper edge of bin 900.
  - `mean_is_the_count_weighted_bin_centre`: 3 in bin 0 and 1 in bin 1023 → `mean_pq == (3.0 * 0.5 + 1023.5) / 4.0 / 1024.0`.
  - `empty_histogram_gives_none`.
  - `starts_and_resets_at_the_clamped_static_peak`: `new(1000.0).peak() == 1000.0`; `new(100.0).peak() == SDR_PEAK_NITS`; `new(20_000.0).peak() == 10_000.0`; `reset` raises `generation()` by 1.
  - `first_stats_after_reset_jump`: `update(stats(400, 0.4), 41 ms)` → `peak() == 400.0`.
  - `downward_cut_is_immediate`: scene mean 0.6 at 1000 cd/m², then one frame with mean 0.5 (difference 0.1 > `CUT_HIGH`) and peak 300 → `peak() == 300.0`.
  - `upward_cut_needs_a_second_frame`: scene mean 0.3 at 300; one frame mean 0.5 peak 2000 → peak still 300; the next frame mean 0.5 peak 1800 → `peak() == 1800.0`.
  - `single_flash_moves_nothing`: scene 0.3 / 300; flash 0.5 / 2000; back to 0.3 / 300 → `peak() == 300.0` and the running mean unchanged (a later frame at mean 0.3 + 0.05 is not a cut candidate).
  - `strobe_does_not_flicker`: 10 alternating flash and scene frames → `peak()` stays 300 for every frame.
  - `in_scene_easing_uses_seconds`: from 300 toward 600 with mean difference below `CUT_LOW`: after `elapsed = 0.2 s` the peak is `300 + 300 * (1 - e^-1)` (rise), and from 600 toward 300 after `1.0 s` it is `600 - 300 * (1 - e^-1)` (fall); the rise result is the same from 25 updates of `8 ms` (exact in nanoseconds, unlike `1/120 s`) and from 5 updates of `0.04 s` (both 0.2 s in total) within `1e-9`.
  - `between_thresholds_eases_and_cannot_cut`: mean difference 0.05 → peak eases, never jumps.
  - `peak_is_clamped`: stats with `peak_nits` 50 → `SDR_PEAK_NITS`; 50 000 → `10_000.0`.

- [x] **Step 2: Run them to see them fail**
  Run: `cargo test -p koma-render peak::` — Expected: compile errors (module missing).

- [x] **Step 3: Implement `peak.rs`**
  - `from_histogram`: total = Σ counts (as `u64`); `None` at 0; the percentile bin is the first whose cumulative count ≥ `ceil(total × PEAK_PERCENTILE)`; `peak_nits = to_linear(Pq, (bin + 1) / BINS)`; `mean_pq = Σ count × (bin + 0.5) / BINS / total`.
  - `PeakTracker` state: `peak`, `mean: Option<f64>` (`None` after a reset), `pending_up: bool`, `generation: u32`. In `update`: `mean == None` → jump (peak and mean from the stats). `d = stats.mean_pq - mean`: `d < -CUT_HIGH` → jump; `d > CUT_HIGH` → if `pending_up` jump, else set `pending_up` and change nothing; otherwise clear `pending_up` and ease `peak` toward `stats.peak_nits` with `1 - exp(-elapsed / period)` (`RISE_PERIOD` when rising, `FALL_PERIOD` when falling) and `mean` with `MEAN_PERIOD`. Every result is clamped to `SDR_PEAK_NITS ..= 10_000.0`.

- [x] **Step 4: Run the tests to see them pass**
  Run: `cargo test -p koma-render peak::` — Expected: all pass.

- [x] **Step 5: Commit** — `feat(render): add the dynamic peak tracker`

### Task 2: Readback ring state machine `readback` (PR 5c-1)

**Files:**
- Create: `crates/koma-render/src/readback.rs`
- Modify: `crates/koma-render/src/lib.rs` (`mod readback;`)

**Interfaces:**
- Produces (crate-private):
  - `pub(crate) const RING_SLOTS: usize = 3;`
  - `pub(crate) enum Outcome { Pending, Mapped, Failed, Abandoned }` (encoded as `u8` 0–3 in the GPU part's atomics).
  - `pub(crate) struct Ring { .. }` with `fn acquire(&mut self, generation: u32) -> Option<usize>`, `fn observe(&mut self, slot: usize, outcome: Outcome)`, `fn take_ready(&mut self) -> Option<(usize, u32)>` (oldest first; returns the slot and its generation and leaves it `Taken`), `fn release(&mut self, slot: usize)`.

- [x] **Step 1: Write the failing tests**
  - `acquires_free_slots_then_refuses`: three `acquire` → `Some(0..3)` in some order, the fourth `None`.
  - `takes_ready_slots_oldest_first`: acquire a, b; `observe(b, Mapped)`, `observe(a, Mapped)` → `take_ready()` gives a then b.
  - `pending_is_not_ready`: `observe(a, Pending)` → `take_ready() == None`.
  - `failed_and_abandoned_slots_become_free`: `observe(a, Failed)` and `observe(b, Abandoned)` → both acquirable again, neither returned by `take_ready`.
  - `taken_slot_is_free_after_release`.
  - `generation_travels_with_the_slot`: `acquire(7)` then mapped → `take_ready() == Some((slot, 7))`.

- [x] **Step 2: Run them to see them fail** — `cargo test -p koma-render readback::`; Expected: compile errors.
- [x] **Step 3: Implement `Ring`** with per-slot state `Free | InFlight { seq: u64, generation: u32 } | Ready { seq, generation } | Taken`, and a `u64` sequence counter (no allocation).
- [x] **Step 4: Run the tests to see them pass.**
- [x] **Step 5: Commit** — `feat(render): add the readback ring state machine`
- [ ] **Step 6: PR checkpoint (5c-1).**

### Task 3: Per-draw uniforms and the new `Output` (PR 5c-2)

**Files:**
- Modify: `crates/koma-render/src/{renderer.rs, uniforms.rs, textures.rs, staging.rs, interop/linux_shim.rs, testing.rs}`, `crates/koma-render/examples/measure.rs`
- Modify: `crates/koma-player/src/{frames.rs, player.rs}`, `crates/koma-viewer/src/window.rs`

**Interfaces:**
- Produces:
  - `pub struct Output<'a> { pub scaler: Scaler, pub encoding: Encoding, pub ambient: f32, pub glass: Option<Glass<'a>>, pub dynamic_peak: bool, pub frame: FrameTiming }` (`Clone, Copy, Debug, PartialEq`; no `Eq`), with `Output::new(scaler, encoding) -> Output<'static>` giving `ambient 0.0, glass None, dynamic_peak true, frame FrameTiming::REPEAT`.
  - `pub struct Glass<'a> { pub target: &'a wgpu::Texture, pub sigma_px: f32 }` (used from Task 7; until then a `Some` returns `RenderError::GlassTarget`).
  - `pub struct FrameTiming { pub new: bool, pub discontinuity: bool, pub elapsed: Duration }` with `pub const REPEAT: FrameTiming` (`new: false`, `discontinuity: false`, `elapsed: ZERO`).
  - `RenderError::GlassTarget` (new variant).
  - `koma_player::Picture` gains `pub discontinuity: bool` (true on the first picture whose epoch differs from the previous shown picture's) and `pub elapsed: Duration` (media time since the previous shown picture of the same epoch; `ZERO` on a discontinuity or the first picture).
  - `SlotMeta` gains `transfer: Transfer` and `static_peak: f64`.

- [x] **Step 1: Write the failing tests**
  - `koma-player` (`frames.rs` tests): `discontinuity_marks_the_first_picture_of_a_new_epoch` (restart with a new epoch → first `take` sets it, the second clears it); `elapsed_is_the_media_time_between_shown_pictures` (pictures at 0, 41.7 ms, 83.4 ms → 0, 41.7 ms, 41.7 ms; after a restart → 0).
  - `koma-render` (`renderer.rs` GPU tests): `paused_frame_redraws_with_new_uniforms`: upload one HDR10 PQ frame, draw with `dynamic_peak: true` then with `false` after feeding the tracker a 300 cd/m² stats (through a `#[cfg(test)]` hook `Renderer::feed_stats_for_test`) → highlight pixels differ and each matches `testing::reference` with the matching curve; `staged_frame_curve_is_corrected_at_draw` (a staged PQ slot draws with the tracker's curve, not the packed static one); `output_new_defaults` (values above).
- [x] **Step 2: Run them to see them fail** — Expected: compile errors.
- [x] **Step 3: Implement**
  - `Renderer` owns a `wgpu::util::StagingBelt` (chunk 4 KiB) and writes the tonemap `vec4` (bytes `128..144`) and `flags.w` (bytes `172..176`) of the convert uniforms, and the scale uniforms, through `belt.write_buffer` on the draw's encoder, then `belt.finish_and_recall_on_submit(encoder)`; `draw_gpu` uses its own encoder the same way instead of `queue.write_buffer`.
  - Scale uniform buffers in `TargetTextures` become `UNIFORM | COPY_DST` (no longer `mapped_uniform`) and are written per draw.
  - The curve for each draw: `Curve::new(tracker.peak())` for PQ with `dynamic_peak`, else `Curve::new(source_peak(hdr))` (5a); a staged slot uses `SlotMeta.transfer` and `.static_peak`.
  - Every existing call site and test builds `Output::new(..)`; `koma-viewer` fills `frame` from `Picture` (`new: fresh`, `discontinuity`, `elapsed`).
- [x] **Step 4: Run the tests to see them pass** — `cargo test -p koma-render -p koma-player -p koma-viewer`.
- [x] **Step 5: Commit** — `feat(render): write changing uniforms per draw`

### Task 4: Compute convert with the histogram (PR 5c-2)

**Files:**
- Create: `crates/koma-render/src/stats.rs` (histogram buffer, readback buffers with their `Arc<[AtomicU8; RING_SLOTS]>` outcomes, the `Ring`, the tracker glue)
- Modify: `crates/koma-render/src/{renderer.rs, textures.rs, uniforms.rs, testing.rs, interop/linux_shim.rs, shaders/convert.wgsl, shaders/convert_semi.wgsl}`

**Interfaces:**
- Consumes: Task 1 (`FrameStats`, `PeakTracker`), Task 2 (`Ring`, `Outcome`), Task 3 (`Output.frame`, `Output.dynamic_peak`).
- Produces: `TIMESTAMP_COUNT = 10` (indices `0..2` convert, `2..4` scale, `4..6` output, `6..8` ambient sum, `8..10` glass; skipped passes still write their pair); `CONVERT_SIZE = 224` with a new `vec4<u32>` `stats` at `208..224`: `[count_histogram, sum_ambient, tiles_x, 0]`; `pub fn wants_redraw(&self) -> bool` on `Renderer` (true while a counted readback has not been applied).

- [x] **Step 1: Write the failing tests** (GPU, `stats.rs` tests; each waits with `PollType::Wait` after every submit)
  - `histogram_counts_match_reference_planar_and_semi_planar`: 10-bit PQ ramps and impulses whose codes lie at least `2^-11` from every bin edge → the read-back counts equal `testing::reference_histogram` exactly, for a planar and an `NV12`/`P010` frame.
  - `no_counting_for_sdr_hlg_or_when_off`, `repeated_draw_does_not_count` (counts after the second draw of the same frame equal those after the first).
  - `dark_bright_and_flash_sequence_follows_the_tracker`: draw a sequence through `draw` → after each readback `renderer.tone_peak_for_test()` equals a `PeakTracker` fed the reference stats.
  - `stale_readback_after_discontinuity_is_dropped` (Review Focus 2): submit a bright frame, draw the next with `discontinuity: true` before polling → the curve uses the new frame's static peak.
  - `stream_change_resets_to_static_peak` (Review Focus 3): PQ, then SDR, then PQ with different `MaxCLL` → static peak of the third stream until its first readback.
  - `paused_frame_converges_after_dynamic_peak_on`: draw one PQ frame with `dynamic_peak: false`, then repeated draws (`FrameTiming::REPEAT`) with `true` → the first counts, `wants_redraw()` is `true` until its readback is applied, and the next draw uses the tracker's curve (Review Focus 1).
  - `full_ring_skips_and_dropped_encoder_frees_its_slot`: three draws without submitting → the fourth counts nothing; dropping those encoders → slots free again.
  - The existing 5a and 5b colour, siting, crop and padding tests keep passing unchanged (the convert output is the same picture); test codes lie at least `1e-4` from a bin edge.
  - Hardware (owner's laptop, `VK_LAYER_KHRONOS_validation` with synchronisation validation on): `play --hw` on the HEVC 10-bit HDR10 clip through VA-API and Vulkan Video reports no validation error.
- [x] **Step 2: Run them to see them fail.**
- [x] **Step 3: Implement**
  - Both convert shaders become `@compute @workgroup_size(16, 16)` entry points; each workgroup converts a 64 × 64 tile (4 × 4 pixels per invocation), writes `textureStore` into the `rgba16float` storage view of the intermediate (which gains `STORAGE_BINDING`), counts `clamp(max(R', G', B'), 0, 1)` into `var<workgroup> hist: array<atomic<u32>, 1024>` when `stats.x == 1`, and adds non-zero bins to the global storage histogram once per tile.
  - In `interop/linux_shim.rs` the acquire barriers (lines 818, 1058) and the DMA-BUF release barrier (1105) use `vk::PipelineStageFlags::COMPUTE_SHADER`, and the semi-planar layout entries (`renderer.rs:686`, `699`) gain `ShaderStages::COMPUTE`.
  - Counting runs on a new frame and on the first draw after a tracker reset; `wants_redraw` is set when a slot is acquired and cleared when its stats are applied or dropped.
  - `run_convert` replaces `run_fullscreen_pass` for convert (also in `linux_shim.rs`); the convert bind groups gain the storage view and the histogram buffer and are rebuilt with the converted texture's generation.
  - Per new frame with counting: `encoder.clear_buffer(histogram)`, dispatch, `copy_buffer_to_buffer` into the acquired readback slot, `map_buffer_on_submit` with a closure holding a guard that stores `Outcome::Abandoned` on drop unless the callback stored `Mapped` or `Failed`.
  - At the start of each draw: `device.poll(PollType::Poll)`, copy atomic outcomes into the `Ring`, `take_ready` → read 4 KiB, `unmap`, `release`; stats whose generation differs from the tracker's are dropped. Reset the tracker on a discontinuity, on a change of transfer, static metadata or size, and when `dynamic_peak` turns on.
- [x] **Step 4: Run the tests to see them pass** — `cargo test -p koma-render`.
- [x] **Step 5: Commit** — `feat(render): count the PQ histogram in convert`

### Task 5: Measure 1b and decide the fallback (PR 5c-2)

**Files:**
- Modify: `crates/koma-render/examples/measure.rs`, `docs/testing/performance.md`, `docs/verify-register.md` (V-89), spec §9

- [x] **Step 1: Extend `measure`** to report all ten timestamps and to run the synthetic 4K PQ frame with counting on and off, and a synthetic 4K SDR frame with nothing counted.
- [x] **Step 2: Measure** on `main` (5a fragment convert) and on the branch: `DRI_PRIME=0 cargo run --release -p koma-render --example measure` (AMD 780M) and `DRI_PRIME=1 …` (RTX 4060), mains power, 600 frames after 30 warm-up frames. Expected output: p50/p99 per pass on both GPUs.
- [x] **Step 3: Decide (V-89).** Keep 1b when its convert + scale time with counting exceeds `main`'s by at most 0.25 ms at p99 on both GPUs **[Call]**. If the compute convert with nothing counted is slower than `main`'s fragment convert + scale on either GPU, keep the fragment convert pipeline for draws that count nothing (spec §7.3) and test that both paths give the same picture. Otherwise add a Task 5b to this pull request: fragment convert writing the signal into alpha plus one compute pass with the same tiling (spec §7.4 Fallback), measure it the same way, and keep the faster. Record the numbers in `performance.md`, close V-89 with the outcome and date, and set the 5c budgets in spec §9. *Outcome (2026-12-19): 1b kept, and the compute convert is used for every draw. On the RTX 4060 the uncounted compute convert is at most 0.06 ms slower at p99, but on the AMD 780M it is 0.25–0.77 ms faster, so no fragment path was kept (a **[Call]** in spec §9, for the owner).*
- [x] **Step 4: Commit** — `perf(render): measure counting in the convert pass`
- [ ] **Step 5: PR checkpoint (5c-2).**

### Task 6: Ambient light (PR 5c-3)

**Files:**
- Create: `crates/koma-render/src/ambient.rs`, `crates/koma-render/src/shaders/ambient_sum.wgsl`
- Modify: `crates/koma-render/src/{stats.rs, renderer.rs, textures.rs, uniforms.rs, testing.rs, shaders/convert.wgsl, shaders/convert_semi.wgsl, shaders/scale.wgsl}`

**Interfaces:**
- Produces: `pub const AMBIENT_SIZE: (u32, u32) = (48, 24);` `pub fn glow(level: f32, rgb: [f64; 3]) -> [f64; 3]` (`decode(level · encode(c))` per channel with the sRGB curves); `pub(crate) fn level(raw: f32) -> f32` (clamp to 0–1, NaN → 0); `pub(crate) fn cell_of(size: (u32, u32), pixel: (u32, u32)) -> (u32, u32)` (`(x · 48 / W, y · 24 / H)`, integer); `pub(crate) fn centre_pixel(size: (u32, u32), cell: (u32, u32)) -> (u32, u32)` (for a cell with no pixel of its own); `pub(crate) fn sums_in_convert(size: (u32, u32)) -> bool` (`W >= 768 && H >= 384`); `pub(crate) const FIXED_POINT_SCALE: f64 = 65_536.0;` `pub(crate) fn bspline(t: f64) -> [f64; 4]`; `SCALE_SIZE = 48` with `[ambient_level, glow_on, 0, 0]` added.

- [x] **Step 1: Write the failing tests**
  - Pure: `glow_matches_the_mock_up_blend` at levels 0, 0.3, 0.5, 0.75, 1 for `c` 0.18 and 1.0; `level_clamps_and_rejects_nan`; `every_pixel_belongs_to_one_cell` (3840 × 2160 and 1920 × 800: counts per cell sum to the pixel count, cells contiguous); `tiny_frames_fill_every_cell` (1 × 1 and 40 × 20: cells without a pixel use `centre_pixel`, Review Focus 5); `sums_in_convert_threshold` (768 × 384 true, 767 × 384 false); `bspline_weights_sum_to_one`.
  - GPU: `ambient_copy_is_the_exact_box_average` (against `testing::reference_ambient`, within `2^-16` plus f16 rounding, for 3840 × 2160, 1920 × 800 and 40 × 20, the last through the direct path); `glow_in_the_bars_matches_reference` (1920 × 1080 into 2560 × 1600 at level 0.5, bars against `glow(bspline-enlarged reference)`); `glow_off_leaves_black_bars_and_the_picture` (bars stay black and the picture is unchanged); `glow_switched_on_while_paused_appears_on_the_next_draw` (copy made on that draw).
- [x] **Step 2: Run them to see them fail.**
- [x] **Step 3: Implement** the per-tile partial sums in both convert shaders when `stats.y == 1` and `sums_in_convert` (fixed-point `u32` workgroup atomics at `FIXED_POINT_SCALE` for R, G, B and a pixel count, at most 5 × 5 cells per tile, one `vec4<u32>` per tile and overlapped cell written to the partial-sum buffer), the `ambient_sum.wgsl` pass (one invocation per cell: adds the partial sums of the tiles overlapping it, or for small crops reads the intermediate directly, then divides into the 48 × 24 `Rgba16Float` copy), and the glow branch in `scale.wgsl` (16 `textureLoad`s with B-spline weights, then `glow`), drawn in bilinear's pass and bicubic's vertical pass.
- [x] **Step 4: Run the tests to see them pass.**
- [x] **Step 5: Commit** — `feat(render): draw ambient light in the bars`
- [x] **Step 6: PR checkpoint (5c-3).**

### Task 7: Glass backdrop (PR 5c-4)

**Files:**
- Create: `crates/koma-render/src/blur.rs`, `crates/koma-render/src/glass.rs`, `crates/koma-render/src/shaders/glass.wgsl`
- Modify: `crates/koma-render/src/{renderer.rs, frame.rs, testing.rs, lib.rs}`

**Interfaces:**
- Produces: `pub fn glass_size(target: (u32, u32)) -> (u32, u32)` (`(ceil(w/4), ceil(h/4))`, at least 1); `pub(crate) struct Kernel { pub(crate) taps: [[f32; 2]; MAX_STORED_TAPS], pub(crate) count: u32 }` and `pub(crate) fn kernel(sigma_quarter_px: f64) -> Kernel` (σ clamped to 24, weights to 3 σ normalised, one-side pairs folded into `(offset, weight)` bilinear fetches; `taps[0]` is the centre).

- [x] **Step 1: Write the failing tests**
  - Pure: `kernel_weights_sum_to_one`, `kernel_is_symmetric_and_folding_is_exact` (folded taps reproduce the unfolded convolution of an impulse within `1e-12`), `sigma_is_clamped_at_scale_factor_four` (σ 30 → same as 24, 37 stored taps), `glass_size_rounds_up` (2561 × 1601 → 641 × 401; 1 × 1 → 1 × 1).
  - GPU: `glass_matches_reference` (reduction in linear light, sRGB encode, Gaussian, dither; tolerance ±1 code value plus the 8-bit sub-texel precision of bilinear sampling), with odd target sizes; `glass_without_frame_is_opaque_black`; `glass_target_wrong_size_submits_nothing` and the same for format and missing `RENDER_ATTACHMENT | TEXTURE_BINDING` usage (Review Focus 4: `RenderError::GlassTarget`, the picture target untouched, no encoder commands); `no_glass_output_unchanged`.
- [x] **Step 2: Run them to see them fail.**
- [x] **Step 3: Implement** three passes in `glass.wgsl` after the scale pass: reduce 4 × 4 from the target-size `Rgba16Float`, average in linear light, sRGB-encode into a quarter-size `Rgba16Float`; horizontal Gaussian into a second quarter-size texture; vertical Gaussian plus IGN dither into the caller's `Rgba8Unorm`. Edges clamp (`textureLoad` with clamped coordinates). Validation runs before any recording.
- [x] **Step 4: Run the tests to see them pass.**
- [x] **Step 5: Commit** — `feat(render): add the glass backdrop`
- [x] **Step 6: PR checkpoint (5c-4).**

### Task 8: `koma-viewer` keys and test panel (PR 5c-5)

**Files:**
- Modify: `crates/koma-viewer/{src/viewer.rs, src/window.rs, ui/viewer.slint, README.md}`

**Interfaces:**
- Produces: `Key::Ambient` (`a`), `Key::DynamicPeak` (`d`), `Key::Glass` (`g`); `Action::Redraw`; `pub struct RenderSettings { pub ambient: f32, pub dynamic_peak: bool, pub glass: bool }` and `Viewer::render_settings(&self) -> RenderSettings`; `pub fn glass_sigma_px(scale_factor: f32) -> f32` (24 × scale factor); `needs_draw(fresh, new_texture, has_drawn, settings_changed, wants_redraw)`; `pub fn title_suffix(settings: RenderSettings) -> &'static str` (`""` or `" (dynamic peak off)"`).

- [x] **Step 1: Write the failing tests** (`viewer.rs`)
  - `a_cycles_ambient_levels`: Off 0.0 → 0.3 → 0.5 → 0.75 → 1.0 → 0.0, each press returning `[Action::Redraw]`, repeats ignored.
  - `d_toggles_dynamic_peak_and_title`, `g_toggles_glass`, `starts_with_glow_off_peak_on_glass_hidden`.
  - `glass_sigma_follows_scale_factor` (1.0 → 24.0, 2.5 → 60.0).
  - `needs_draw_on_settings_change_or_pending_readback` (Review Focus 1: true when only `settings_changed` or only `wants_redraw` is true).
- [x] **Step 2: Run them to see them fail.**
- [x] **Step 3: Implement** the keys (token copies `AMBIENT_LEVELS = [0.0, 0.3, 0.5, 0.75, 1.0]` and `GLASS_BLUR_LOGICAL_PX = 24.0`, each commented with its token name and the owner's exception of 2026-12-19); in `window.rs` build `Output` from `render_settings()`, create the glass texture with `glass_size` alongside the picture texture and recreate both together, pass `Glass { target, sigma_px: glass_sigma_px(window.scale_factor()) }` when shown; in `viewer.slint` add `in property <image> glass-image; in property <bool> glass-visible;` and an `Image` over the right third (`x: parent.width * 2 / 3`, `width: parent.width / 3`, `height: 100%`, clip x and width from viewer.rs's rounded `glass_panel_clip` via `glass-clip-x` and `glass-clip-width`, `image-fit: fill`, `visible: glass-visible`); `--measure` prints the ten timestamps.
- [x] **Step 4: Run the tests to see them pass** — `cargo test -p koma-viewer`; `cargo xtask lint-tokens` → `[ok]`.
- [x] **Step 5: Commit** — `feat(viewer): add ambient, peak and glass keys`

### Task 9: HDR test clip, measurements and docs (PR 5c-5)

**Files:**
- Modify: `crates/koma-ffmpeg/tests/media/{generate.sh, generated.txt}`, `docs/testing/{sample-media.md, performance.md}`, `docs/{progress.md, roadmap.md, verify-register.md}`, `crates/koma-render/README.md`, spec §9

- [x] **Step 1: Add `hdr10-cuts.mkv` to `generate.sh`:** 3 s (built as 4 s, 96 frames: three flashes 0.5 s apart do not fit after 2.5 s of segments; ruling 2026-12-20), 24 fps, 640 × 360 HEVC Main 10 (`libx265`, BT.2020, PQ, mastering 1000 cd/m², MaxCLL 1000) built from `lavfi` segments: dark (≈ 100 cd/m² highlights) 0.5 s, cut to bright (≈ 1000 cd/m²) 0.5 s, cut back to dark 0.5 s, a highlight that grows over 1 s, three single-frame flashes 0.5 s apart; record its checksum in `generated.txt` and describe it in `sample-media.md` (the checksum went into `sample-media.md`'s table with the other clips; `generated.txt` lists only the tools).
- [x] **Step 2: Measure** the 5c passes on both GPUs with `measure` (synthetic 4K PQ) and `koma-viewer --measure 8` on the 4K sample with the glow at Balanced and glass shown; record p50/p99 per pass and UI-thread time in `performance.md`; check against the budgets set in Task 5.
- [x] **Step 3: Close V-88 if possible:** render a hard edge under a Slint `backdrop-blur` in `koma-viewer` (temporary local check, not committed) and compare with encoded and linear references; record the outcome and date, or leave it open with what was found (outcome 2026-12-20: the Skia surface could not be read back; V-88 stays open for the owner's visual check).
- [x] **Step 4: Update docs:** `progress.md` (step 5c complete; the owner's check under Waiting on the owner: 5.7 visual check with `D` comparison, `hdr10-cuts.mkv`, glow levels against the mock-up, the glass test panel); `roadmap.md` step 5 status; the `koma-render` README API and invariants; spec §9 with the final [Call] values.
- [x] **Step 5: Commit** — `docs: record step 5c measurements`
- [ ] **Step 6: PR checkpoint (5c-5).**
