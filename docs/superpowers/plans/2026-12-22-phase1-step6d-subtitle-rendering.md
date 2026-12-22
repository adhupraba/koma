# Subtitle Rendering in koma-render and koma-viewer (Phase 1 Step 6d) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Draw the player's subtitle canvas over the picture on the GPU, and let the owner choose, shift and restyle subtitles in `koma-viewer` on real films.

**Architecture:** `koma-render` owns one `Rgba8Unorm` canvas texture, fed by `Renderer::set_subtitles`, which uploads only the box that changed. A new pass blends it in linear light into the scaled picture, after the scale pass and before the output and glass passes. `koma-viewer` finds sidecar files, passes the surface size and each new canvas on, and maps development keys to player commands.

**Tech Stack:** Rust 1.95.0 (edition 2024); `wgpu =30.0.2` (WGSL); Slint `~1.19.1`; `koma-subs` (sidecar matching, text decoding); `tempfile` 3 for tests.

**Spec:** [step 6 design](../specs/2026-12-20-koma-subs-step6-design.md) §6.3, §6.4, §6.6, §6.8, §7, §9, §11 and §12 (the parts for 6d); [ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md), [ADR-0046](../../adr/0046-development-viewer-crate.md), [ADR-0050](../../adr/0050-mutation-budget-900-s-and-in-place-ci.md), [ADR-0052](../../adr/0052-subtitles-rendered-through-libass.md).

## Rulings from the plan review

- Every task ends with `cargo clippy -p <crate> --all-targets --locked -- -D warnings`.
- Task 1: refuse a canvas side above `max_texture_dimension_2d`; document the new public items.
- Task 2: compute the source coordinate as `(t + 0.5) * C / T - 0.5` in the touched test; give the render README the `sub` measure case text.
- Task 3: also test that a clear canvas gives exactly `reference(...)`, so nothing is dead code.
- Task 5: wait for the GPU after each submit, outside the timed part.
- Task 7: only files are sidecar candidates; a `.sub` head must parse as MicroDVD.
- Task 8: call `set_subtitles(None)` when `set_subtitles` fails.
- Task 9: decide on full-frame uploads for typeset ASS too, not only bitmaps.
- PR 6d-1 corrects spec §6.6 (subtitles are set on the renderer, not carried in `Output`) and adds its `docs/progress.md` entry.

## Scope
In: the canvas texture and its upload, the subtitle pass with its timestamps, the `sub` measure case, sidecar discovery, the viewer keys and title, the end-to-end check, the measurements and the closing documents of step 6.
Out: VobSub `.idx`/`.sub` pairs, scaling bitmap subtitles on the GPU (only if Task 9 shows that real files need it), subtitle settings in the real interface (step 11).

## Global Constraints
- GPU output is compared with an `f64` reference on a real adapter: no golden images, never skipped. Every shader branch has a test.
- The canvas is premultiplied, sRGB-encoded RGBA8. In the shader `a` is the canvas alpha, the colour is un-premultiplied and sRGB-decoded, and `out = colour_linear * a + dst * (1 - a)` in linear light with 1.0 = SDR white.
- `TIMESTAMP_COUNT` is 12. Pair 10–11 belongs to the subtitle pass and is always written on a timed draw, by an empty pass when nothing is drawn.
- Budget: the pass costs under 0.1 ms p50 for a full-width two-line cue at 2560 × 1600 on both the RTX 4060 and the AMD 780M **[Call]**.
- No heap allocation per frame in Koma's code. A draw with unchanged subtitles uploads nothing.
- `koma-render` does not depend on `koma-subs`. `unsafe` stays in `interop`. No new coverage exclusion.
- Logs and errors carry no file names, paths or subtitle text ([ADR-0028](../../adr/0028-diagnostics-without-telemetry.md)). Tests and documents use synthetic names; the owner's films are never named.
- Windows runs the GPU tests on a software adapter, so every mutant in `koma-render` is expensive. Keep GPU tests few, with pictures of at most 32 × 32 pixels.
- Each task ends with `cargo fmt`, `cargo clippy -p <crate> --all-targets` and the crate's tests passing. Direct `cargo` runs on FFmpeg crates need `eval "$(cargo xtask ffmpeg env)"`.
- GPU test and measuring runs are serialised: only one lane uses a GPU at a time.
- Commits follow AGENTS.md §6.

## Review Focus
1. **A subtitle changes while the film is paused** (track, style or delay): the picture is drawn again at once. Test: Task 8, `a_subtitle_change_alone_needs_a_draw`.
2. **A subtitle ends, or subtitles are switched off:** no part of the old text stays, now or under the next text. Tests: Task 1, `an_upload_erases_what_the_texture_held`; Task 2, the `cleared` case.
3. **The window is resized and the canvas still has the old size:** the old canvas is stretched over the whole surface, without lines or cut edges. Test: Task 2, the `stretched` and `shrunk` cases with content on all four edges.
4. **A soft edge next to transparent pixels:** no dark or bright fringe, and no division by zero at alpha 0. Test: Task 2, the half-transparent and clear pixels of the test canvas.
5. **Odd folders:** `subs` in lower case, a link to a folder, a file called `Subs`, a folder that cannot be listed, or a VobSub `.sub`. The film always opens; only usable sidecars are listed. Tests: Task 7.

## Verified facts the tasks rely on
Checked in the source on 2026-12-22.
- `draw` and `draw_timed` take no queue; every draw path, including the hardware one in `interop/linux_shim.rs`, ends in `Renderer::scale_and_output`.
- `run_fullscreen_pass` clears its target and `fullscreen_entry_pipeline` sets no blending, so the new pass needs its own pipeline and its own render pass.
- `Rgba16Float` is blendable without an optional feature (`wgpu-types-30.0.2/src/texture/format.rs`).
- wgpu clears a new texture to zero before a first partial `write_texture` (`wgpu-core-30.0.2/src/device/queue.rs`).
- Everything outside `SubtitleCanvas::dirty()` is zero. The player lends up to four canvases in turn, so `dirty()` of one says nothing about the texture's content, which came from another.
- `Picture::fresh_subtitles` is also true when the subtitles have gone (`subtitles` is then `None`).
- `Player::set_subtitle_output` ignores a repeated size.
- `match_sidecars` calls `is_microdvd` only for `.sub` names. `LocalSource::list` reports a link to a folder as `EntryKind::File`, but listing the link works.
- `window.rs` destructures the pass times as an array of `TIMESTAMP_COUNT / 2` items, so it stops compiling when the count changes.

## Lanes, order and ownership
A lane is one developer in one git worktree. No two lanes that run at the same time touch the same file.

| Lane | Task | Files (all of them) | Needs |
|---|---|---|---|
| **Base** | 1 | `crates/koma-render/src/{lib.rs, frame.rs, renderer.rs, subtitles.rs}`, `crates/koma-render/examples/measure.rs`, `crates/koma-viewer/src/window.rs` | nothing |
| **A** pass | 2 | `crates/koma-render/src/{subtitles.rs, renderer.rs, shaders/subtitles.wgsl}`, `crates/koma-render/README.md` | 1; its GPU test also needs 3 |
| **B** reference | 3 | `crates/koma-render/src/testing.rs` | 1 |
| **C** player and measure | 4, 5 | `crates/koma-player/{src/picture.rs, src/lib.rs, README.md}`, `crates/koma-render/examples/measure.rs` | 1 |
| **D** keys | 6 | `crates/koma-viewer/src/viewer.rs` | nothing |
| **E** sidecars | 7 | `crates/koma-viewer/{src/sidecars.rs, src/main.rs, Cargo.toml}`, `Cargo.lock` | nothing |
| **Join** | 8 | `crates/koma-viewer/{src/window.rs, src/main.rs, src/viewer.rs, README.md}` | 1, 4, 6, 7 |
| **Close** | 9 | `docs/` only | all |

- **Start at once, together:** Base, D and E. **After Task 1:** A, B and C together. **Then** Task 8, which compiles without Task 2 but shows subtitles only with it. **Last** Task 9.
- The coordinator merges the lanes into the pull request branch. Lane B is merged into lane A before Task 2's GPU test, which compares with it.

### Interfaces fixed up front
Task 1 creates the first two; the lanes may write against them before it lands.

```rust
// koma_render (crates/koma-render/src/subtitles.rs, re-exported from lib.rs)
#[derive(Clone, Copy, Debug)]
pub struct SubtitleImage<'a> {
    /// Row-major premultiplied, sRGB-encoded RGBA8, exactly width * height * 4 bytes.
    pub pixels: &'a [u8],
    pub width: u32,
    pub height: u32,
    /// The box holding every non-zero pixel; None when there is none.
    pub content: Option<layout::Rect>,
}
impl Renderer {
    pub fn set_subtitles(&mut self, device: &wgpu::Device, queue: &wgpu::Queue,
        image: Option<&SubtitleImage<'_>>) -> Result<(), RenderError>;
}
// crates/koma-render/src/testing.rs (Task 3)
pub(crate) fn reference_with_subtitles(frame: &SourceFrame<'_>, target_size: (u32, u32),
    output: Output<'_>, image: &SubtitleImage<'_>) -> Vec<[u8; 4]>;
// koma_player (Task 4)
pub fn subtitle_image(canvas: &SubtitleCanvas) -> SubtitleImage<'_>;
// koma-viewer viewer.rs (Task 6)
impl Viewer {
    pub fn set_subtitle_tracks(&mut self, tracks: &[Track]);
    pub fn subtitle_title(&self) -> String;
}
// koma-viewer sidecars.rs (Task 7)
pub fn discover(source: &LocalSource, film: &VPath) -> Vec<Sidecar>;
```

Code that only a later task uses carries `#[cfg_attr(not(test), expect(dead_code, reason = "used from plan task N"))]`; task N removes it.

## Pull Request Batches

| PR | Tasks | Estimated mutants |
|---|---|---|
| **6d-1** `feat(render): draw subtitles on the picture` | 1–5 | 40–60, nearly all in `koma-render` |
| **6d-2** `feat(viewer): choose and show subtitles` | 6–9 | 45–65, all in `koma-viewer` |

The estimates are not measurements: count with `cargo mutants --list --in-diff` before each pull request. The limit is about 75. If 6d-1 is above it, or its slowest shard is likely to pass 900 s, split it: Tasks 1 and 3 first, then Tasks 2, 4 and 5. The step 6c pull requests merge first; 6d-1 merges before 6d-2.

### PR checkpoint (each pull request)
- [ ] Rebase the branch onto `main` before its first push, stage new `.rs` files, run `cargo xtask ci --base origin/main` with `TMPDIR` on disk; every line `[ok]`.
- [ ] 6d-1 only: run Task 5's `sub` case on both GPUs and put the numbers in the pull request; Task 9 records them in the documents.
- [ ] Open the pull request with the template and the gate output, record the independent whole-branch review as a comment, squash-merge when all ten checks are green.

---

### Task 1: Canvas texture, upload and the sixth timestamp pair (Base)

**Files:**
- Create: `crates/koma-render/src/subtitles.rs` (with its tests)
- Modify: `crates/koma-render/src/lib.rs`, `crates/koma-render/src/frame.rs` (`RenderError`), `crates/koma-render/src/renderer.rs`, `crates/koma-render/examples/measure.rs` (`PASS_NAMES`), `crates/koma-viewer/src/window.rs` (measurement only)

**Interfaces:**
- Consumes: `textures::create_2d`, `layout::Rect`, `skipped_pass`, `compute_timestamps`.
- Produces: `SubtitleImage` and `Renderer::set_subtitles` as above; `RenderError::SubtitleImage` ("subtitle image does not fit its size"); `TIMESTAMP_COUNT = 12`; and, for Task 2:
  - `pub(crate) struct SubtitleLayer` with `new(device: &wgpu::Device) -> Self`, `set(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, image: Option<&SubtitleImage<'_>>) -> Result<(), RenderError>` and `shown(&self) -> Option<Rect>`. The renderer holds it as the field `subtitles`.
  - `fn union(a: Rect, b: Rect) -> Rect` and `SubtitleImage::check(&self) -> Result<(), RenderError>` (private).

Behaviour of `set`:
- `None`, or an image whose `content` is `None`, shows nothing and uploads nothing. The texture and the record of what it holds stay.
- Otherwise it uploads the union of the box the texture holds and the new `content`, taken from the new image. The box it holds is then `content`.
- Another size makes a new texture (`TEXTURE_BINDING | COPY_DST`, plus `COPY_SRC` under `cfg(test)`, as `scaled_texture` does), which holds nothing.
- `check` runs first; on an error nothing changes. It refuses a zero side, a `pixels` length other than `width * height * 4` (computed in `usize` with `checked_mul`), an empty `content` and a `content` that leaves the image (checked in `u64`).

- [x] **Step 1: Write the failing CPU tests** in `subtitles.rs` (boxes are `{x, y, width, height}`)
  - `union_covers_both_boxes`: `union({2,3,4,5}, {1,6,2,7}) == {1,3,5,10}` and the same with the arguments swapped; `union(a, a) == a`.
  - `check_refuses_images_that_do_not_fit`: a 4 × 2 image with 32 bytes and content `{0,0,4,2}` is `Ok`; each of these is `Err(RenderError::SubtitleImage)`: 31 bytes, 33 bytes, width 0 with no bytes, height 0 with no bytes, content `{1,0,4,2}`, content `{0,1,4,2}`, content `{0,0,0,2}`, content `{0,0,4,0}`, content `{u32::MAX,0,1,1}`.
- [x] **Step 2: Write the failing GPU test** `an_upload_erases_what_the_texture_held` (one test, one device, 8 × 8 images)
  - Image 1 has the byte value 10 in all of `{1,1,2,2}`, image 2 the value 20 in `{4,5,3,2}`. After `set(1)` then `set(2)` the texture read back with `read_rgba8` equals image 2 everywhere.
  - `set(1)`, `set(None)`, `set(2)`: equals image 2; `shown()` was `None` in between.
  - An image with `content: None` gives `shown() == None`.
  - Only the box is uploaded: after image 2, an image with `content` `{0,0,1,1}` whose bytes also hold the value 99 at (7, 0), outside both boxes and their union, leaves (7, 0) at zero.
  - A 6 × 4 image afterwards makes a texture of 6 × 4 that equals it. A refused image leaves texture and `shown()` as they were.
- [x] **Step 3: Extend the timing tests** in `renderer.rs`: `assert_pass_stamps` gains `("subtitles", [stamps[10], stamps[11]])`.
- [x] **Step 4: Run** `cargo test -p koma-render subtitles`. Expected: does not compile (`SubtitleLayer` missing).
- [x] **Step 5: Implement.** `scale_and_output` calls `skipped_pass(encoder, "koma subtitles (skipped)", compute_timestamps(timestamps, 10))` straight after `record_scale`. `write_texture` gets the whole pixel slice with `offset` at the box's first pixel and `bytes_per_row = width * 4`, so nothing is copied into a buffer of ours.
- [x] **Step 6: Follow the new count** in `measure.rs` (`PASS_NAMES: [&str; 6]`, last `"subtitles"`) and `window.rs` (`[c, sc, o, a, g, s]`, a `subtitle_ms` series, its report line, and `s` in `gpu_sum`).
- [x] **Step 7: Run** `cargo test -p koma-render` and `cargo clippy -p koma-render -p koma-viewer --all-targets`. Expected: pass.
- [x] **Step 8: Commit** `feat(render): upload the subtitle canvas`

### Task 2: The subtitle pass (Lane A)

**Files:**
- Create: `crates/koma-render/src/shaders/subtitles.wgsl`
- Modify: `crates/koma-render/src/subtitles.rs`, `crates/koma-render/src/renderer.rs` (`scale_and_output` and the timed test), `crates/koma-render/README.md`

**Interfaces:**
- Consumes: Task 1's `SubtitleLayer`; Task 3's `reference_with_subtitles`; `stage`, `uniform_buffer`, `uniform_entry`, `texture_entry`, `pass_timestamps`.
- Produces: `SubtitleLayer::record(&self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder, target_view: &wgpu::TextureView, target: (u32, u32), timestamps: Option<&wgpu::QuerySet>) -> bool`, false when it recorded nothing; `fn touched(content: Rect, canvas: (u32, u32), target: (u32, u32)) -> Option<Rect>`.

Decisions:
- **Position:** the canvas covers the whole target. Target pixel `t` samples `u = (t + 0.5) * ratio - 0.5` with `ratio = canvas / target` per axis, passed as `f32` in a 16-byte uniform. At the same size the ratio is exactly 1 and the fraction exactly 0, so one code path serves both cases.
- **Filter:** the four taps are read with `textureLoad`, clamped to the edge, and mixed as stored (premultiplied and encoded). Then `c = min(rgb / a, 1)` is sRGB-decoded. The shader returns `vec4(decode(c) * a, a)`, and zero when `a` is 0.
- **Blend:** fixed-function, `src * One + dst * OneMinusSrcAlpha` for colour and alpha, `LoadOp::Load`, on `scaled_view`.
- **Scissor:** `touched` gives the target pixels of which a tap can fall on `content`. Per axis, with `x` and `w` of the content, canvas side `C` and target side `T`, in `i64`: `start = ceil(((2x - 1)T - C) / 2C)` and `end = ceil(((2(x + w) + 1)T - C) / 2C)`, both clamped to `0..=T`; `None` when an axis is empty.
- The pipeline is made in `SubtitleLayer::new`, not at the first subtitle, which would stall the UI thread. The bind group is made with the texture.

- [x] **Step 1: Write the failing tests for** `touched`
  - `touched_is_exact`, for each axis alone with the other one full: canvas 16, target 16, `x=4 w=2` → 3..6; canvas 8, target 16, `x=2 w=2` → 3..9; canvas 16, target 8, `x=15 w=1` → 7..8; canvas 16, target 16, `x=0 w=16` → 0..16; canvas 16, target 4, `x=0 w=1` → `None`.
  - `touched_holds_every_pixel_that_reads_content`: for all canvas and target sides 1 to 9 and all content spans, each `t` whose clamped taps `floor(u)` and `floor(u) + 1` (in `f64`, a tap of weight 0 not counted) meet the content lies inside the result.
- [x] **Step 2: Run** `cargo test -p koma-render touched`. Expected: does not compile. Implement `touched`; the tests pass.
- [x] **Step 3: Write the failing GPU test** `subtitles_match_the_reference` (one test, one renderer, a 16 × 12 SDR colour ramp as the picture, target 24 × 18, bilinear). The test canvas has content on all four edges and, inside it, opaque white, yellow (#FFE27A) at alpha 128, black at alpha 217, a pixel of alpha 1, and clear pixels. Compare with `reference_with_subtitles` by `assert_image_near`:
  - `same size`: canvas 24 × 18; `stretched`: canvas 16 × 12; `shrunk`: canvas 30 × 20.
  - `small box`: canvas 24 × 18 with content in `{5,4,6,3}` only.
  - `cleared`: `set_subtitles(None)` gives, byte for byte, the picture of the same renderer before its first subtitle.
  - `glass`: with an opaque white block and glass on, the glass texture matches `reference_glass` of the `scaled_texture()` read back (`assert_glass_near`), and differs from the glass without subtitles.
- [x] **Step 4: Run** `cargo test -p koma-render subtitles`. Expected: FAIL, the picture has no subtitles.
- [x] **Step 5: Implement** the shader, pipeline and `record`. `scale_and_output` keeps Task 1's skipped pass for the case that `record` returned false. Remove Task 1's dead-code marks.
- [x] **Step 6: Time both forms of the pair:** in `assert_draw_timed_gpu_queries` set a subtitle image for the bicubic draw only, so the pair is written once by the pass and once by the skipped pass.
- [x] **Step 7: Run** `cargo test -p koma-render`. Expected: pass. Update the README (public API, pass order, timestamp pairs, invariants).
- [x] **Step 8: Commit** `feat(render): blend subtitles in linear light`

### Task 3: The `f64` reference for subtitles (Lane B)

**Files:**
- Modify: `crates/koma-render/src/testing.rs`

**Interfaces:**
- Consumes: `SubtitleImage`, `transfer::to_linear(Transfer::Srgb, _)`, `clamp_idx`, `floor_i64`.
- Produces: `reference_with_subtitles` as above; `fn blend_subtitles(scaled: &mut [[f64; 3]], target: (u32, u32), image: &SubtitleImage<'_>)`.

`reference_at_peak` is split into the part up to the scaled linear picture and the part that encodes and dithers; its results do not change. The reference is written from the formulas in Global Constraints and Task 2's decisions, not from the shader. It reads every pixel of the image and ignores `content`, so a wrong scissor or upload box shows as a difference.

- [x] **Step 1: Write the failing tests** (no GPU), with values worked out by hand, to 1e-9
  - `reference_blends_in_linear_light`, 1 × 1 over `dst = 0.25`: `[255,255,255,255]` → 1.0; `[0,0,0,0]` → 0.25; `[0,0,0,51]` → 0.2; `[128,128,128,128]` → `128/255 + 0.25 * 127/255`.
  - `reference_unpremultiplies_before_decoding`: `[64,0,0,128]` over 0 → red `to_linear(Srgb, 0.5) * 128/255`, green and blue 0.
  - `reference_stretches_between_pixels`: a 2 × 1 canvas, clear then opaque white, over 0 on a 4 × 1 target gives 0, 0.25, 0.75 and 1.
- [x] **Step 2: Run** `cargo test -p koma-render reference_`. Expected: does not compile.
- [x] **Step 3: Implement** both functions and the split.
- [x] **Step 4: Run** `cargo test -p koma-render`. Expected: pass, the existing tests that use the reference included.
- [x] **Step 5: Commit** `test(render): add the subtitle reference`

### Task 4: `subtitle_image` in the player (Lane C)

**Files:**
- Modify: `crates/koma-player/src/picture.rs` (with its tests), `crates/koma-player/src/lib.rs` (re-export), `crates/koma-player/README.md`

**Interfaces:**
- Consumes: `SubtitleImage`; `SubtitleCanvas::{width, height, pixels, dirty}`.
- Produces: `pub fn subtitle_image(canvas: &SubtitleCanvas) -> SubtitleImage<'_>`, beside `source_frame` and `gpu_frame`, because step 11's window needs it too.

- [x] **Step 1: Write the failing test** `a_canvas_is_lent_as_a_subtitle_image`: a new 6 × 4 canvas gives width 6, height 4, 96 bytes and `content: None`. After `compose_bitmaps` with one opaque 2 × 1 bitmap at (3, 2), source and video rectangle both 6 × 4, `content` is `{3,2,2,1}` and `pixels` is the canvas's own slice (`std::ptr::eq`).
- [x] **Step 2: Run** `cargo test -p koma-player a_canvas_is_lent`. Expected: does not compile.
- [x] **Step 3: Implement** it, run again (pass) and add it to the README.
- [x] **Step 4: Commit** `feat(player): lend the canvas to the renderer`

### Task 5: The `sub` measure case (Lane C)

**Files:**
- Modify: `crates/koma-render/examples/measure.rs`

**Interfaces:**
- Consumes: `SubtitleImage`, `Renderer::set_subtitles`.
- Produces: the case `sub`, run as `cargo run --release -p koma-render --example measure sub`.

- [x] **Step 1: Add** `Case::PqSubtitles`, name `sub` (`ALL` then has 12 entries): the `pq` case with a 2560 × 1600 canvas, set once before the first draw. Its content is a full-width box as high as two lines of medium text, `{0,1440,2560,120}`, filled with an 8 × 8 pattern of opaque white, 85 % black, a half-transparent edge and clear pixels. Every other case calls `set_subtitles(None)`.
- [x] **Step 2: Print** with the `sub` results the UI-thread time of one `set_subtitles` of that box, and of one full 3840 × 2160 box, each the median of 100 calls that alternate two images, with a submit after each.
- [x] **Step 3: Run** `cargo clippy -p koma-render --examples`. Expected: pass. After Task 2 is merged, run `sub` and `pq` once per GPU (`DRI_PRIME=0` and `1`, one after the other); the `subtitles` line is above zero in `sub` and about zero in `pq`.
- [x] **Step 4: Commit** `perf(render): measure the subtitle pass`

### Task 6: Subtitle keys and title in the view-model (Lane D)

**Files:**
- Modify: `crates/koma-viewer/src/viewer.rs` (with its tests)

**Interfaces:**
- Consumes: `koma_core::{Track, TrackId, TrackKind, TrackSource, TextStyle, SubtitleSize, SubtitleColour, SubtitleBackground, Command, PlayerEvent}`.
- Produces: `Viewer::set_subtitle_tracks` and `Viewer::subtitle_title` as above; `Key::{Subtitles, DelayDown, DelayUp, SubtitleSize, SubtitleColour, SubtitleBackground}`. `Action` and every existing signature stay, so `window.rs` compiles unchanged.

Behaviour:
- `Subtitles` (`C`): Off → each subtitle track in `Playable` order (embedded, then sidecars) → Off, starting from the player's last `PlayerEvent::Tracks`. It assumes its own choice until the player answers, so two quick presses move two steps. Without subtitle tracks it does nothing. A failed track stays in the cycle, because choosing it again retries it.
- `DelayDown` / `DelayUp` (`[` / `]`): 100 ms earlier / later **[Call]**, repeating while held.
- `SubtitleSize` (`S`): Medium → Large → Small → Medium. `SubtitleColour` (`Y`): White ↔ Yellow. `SubtitleBackground` (`B`): Outline ↔ Box. Each sends the whole `TextStyle`.
- All but the delay keys ignore repeats. `C`, `[` and `]` also return `Action::Redraw`, which refreshes the title.

- [x] **Step 1: Write the failing tests** with four tracks: audio 1; subtitle 3 (`en`); subtitle 4 (`en`, hearing impaired); subtitle 7 (`de`, forced, sidecar)
  - `c_cycles_off_and_every_subtitle_track`: from Off the sent ids are `Some(3), Some(4), Some(7), None, Some(3)`, all with `TrackKind::Subtitle`; after `PlayerEvent::Tracks` with `subtitle: Some(TrackId(4))` the next is `Some(7)`; after one with an id that is not in the list the next is `Some(3)`.
  - `c_without_subtitle_tracks_does_nothing`: no actions, title `""`.
  - `brackets_shift_by_100_ms`: `]`, `]` (repeat), `[`, `[`, `[` send 100, 200, 100, 0, −100 ms.
  - `style_keys_send_the_whole_style`: `S` → Large/White/Outline; `S` → Small; `S` → Medium; `Y` → Medium/Yellow/Outline; `B` → Medium/Yellow/Box; `Y` and `B` again → the default. Repeats of `C`, `S`, `Y` and `B` give nothing.
  - `the_title_names_the_subtitles`: `" (subtitles off)"`; id 3 `" (subtitles 1/3 en)"`; id 4 `" (subtitles 2/3 en SDH)"`; id 7 `" (subtitles 3/3 de forced sidecar)"`; a track without a language shows `und`; with a delay `" (subtitles 1/3 en, delay -200 ms)"`; after `TrackFailed` of id 3 `" (subtitles 1/3 en, failed)"`, which goes when `C` is pressed; `TrackFailed` of audio 1 changes nothing.
- [x] **Step 2: Run** `cargo test -p koma-viewer`. Expected: does not compile.
- [x] **Step 3: Implement**, with dead-code marks "used from plan task 8" on the new variants and methods.
- [x] **Step 4: Run** the tests and `cargo clippy -p koma-viewer --all-targets`. Expected: pass.
- [x] **Step 5: Commit** `feat(viewer): add subtitle keys to the model`

### Task 7: Find sidecar files (Lane E)

**Files:**
- Create: `crates/koma-viewer/src/sidecars.rs` (with its tests)
- Modify: `crates/koma-viewer/src/main.rs`, `crates/koma-viewer/Cargo.toml` (dependency `koma-subs`, dev-dependency `tempfile = "3"`), `Cargo.lock`

**Interfaces:**
- Consumes: `koma_subs::sidecar::match_sidecars(film_name, folder_names, subs_folder, is_microdvd)`, `koma_subs::text::decode`, `koma_subs::microdvd::parse_with_frame_rate`, `LocalSource::{list, open}`, `RandomAccess::read_at`, `koma_player::Sidecar`.
- Produces: `pub fn discover(source: &LocalSource, film: &VPath) -> Vec<Sidecar>`; `fn is_microdvd(head: &[u8]) -> bool`.

Behaviour:
- The film lies in the root of `source`, as `open_film` sets it up. All errors mean "no sidecars from there"; none stops the film.
- The `Subs` folder is the first root entry named `Subs`, ignoring ASCII case and whatever its `EntryKind`, that can be listed.
- For a `.sub` file the first 4096 bytes are read and decoded. `is_microdvd` parses the whole decoded head. It is false when the head cannot be decoded or is blank, or when `parse_with_frame_rate(head, 25.0)` gives `ParseError::Malformed`, and true otherwise. This accepts a frame-rate line and a cue with a bad time, and refuses VobSub's binary data.
- `title` is `None`. A name that `VPath::new` refuses is left out.

- [x] **Step 1: Write the failing tests** with `tempfile::tempdir` and a film named `film.mkv`
  - `is_microdvd_wants_a_cue_line_first`: true for `{5}{20}Hello`, `{1}{1}25.000`, a blank line followed by `{5}{20}Hello`, a UTF-8 byte-order mark before it, and `{5}{}Hello`; false for no bytes, blank lines, `Hello`, and `[0x00, 0x00, 0x01, 0xBA, 0x44]`.
  - `discover_lists_matching_files`: `film.en.srt`, `film.sub` (MicroDVD), `film.de.sub` (the five VobSub bytes), `other.srt` and `subs/English.srt` give exactly the paths `film.en.srt`, `subs/English.srt` and `film.sub` in this order, with languages `en`, `en` and none.
  - `discover_keeps_the_flags`: `film.en.forced.srt` is forced; `film.en.sdh.srt` is hearing impaired.
  - `discover_survives_odd_folders`: a file called `Subs` gives only the film folder's sidecars; a source whose root does not exist gives none.
  - `discover_follows_a_linked_subs_folder` (`#[cfg(unix)]`): `Subs` is a symbolic link to a folder with `English.srt`.
- [x] **Step 2: Run** `cargo test -p koma-viewer sidecars`. Expected: does not compile.
- [x] **Step 3: Implement** and call it in `open_film`: `playable(&[(location, info)], &sidecars)`. Log only the number of sidecars.
- [x] **Step 4: Run** the tests, clippy for all targets and `cargo deny check`. Expected: pass.
- [x] **Step 5: Commit** `feat(viewer): find subtitle files`

### Task 8: Wire the window (Join)

**Files:**
- Modify: `crates/koma-viewer/src/window.rs`, `crates/koma-viewer/src/main.rs`, `crates/koma-viewer/src/viewer.rs` (`needs_draw`, dead-code marks), `crates/koma-viewer/README.md`

**Interfaces:**
- Consumes: `Renderer::set_subtitles`, `koma_player::subtitle_image`, `Player::set_subtitle_output`, `Picture::{subtitles, fresh_subtitles}`, Task 6's keys and methods.
- Produces: `needs_draw(fresh, fresh_subtitles, new_texture, has_drawn, settings_changed, wants_redraw) -> bool`; `WindowOptions` gains `tracks: Vec<Track>`, taken from `film.playable.tracks()` before `Command::Open` takes the film.

- [x] **Step 1: Write the failing test** `a_subtitle_change_alone_needs_a_draw`: `needs_draw(false, true, false, true, false, false)` is true, and with `fresh_subtitles` false it is false. Update the existing calls.
- [x] **Step 2: Run** `cargo test -p koma-viewer`. Expected: does not compile. Add the parameter; the tests pass.
- [x] **Step 3: Keys and title.** `map_slint_key` maps `c`, `[`, `]`, `s`, `y` and `b` (letters in both cases). The title is `{base}{title_suffix(settings)}{viewer.subtitle_title()}`, set from one helper at start, on `Action::Redraw`, and on `PlayerEvent::Tracks` and `PlayerEvent::TrackFailed`.
- [x] **Step 4: Events.** `PlayerEvent::Subtitles` asks for a redraw, like `Picture` and `State`.
- [x] **Step 5: Size.** At both places that make the video texture (`RenderingSetup` and the size change in `BeforeRendering`), call `player.set_subtitle_output((phys.width, phys.height))`. A window without area returns earlier and gives no size.
- [x] **Step 6: Canvas.** Straight after `frame_at`, before both draw paths and before `picture` is dropped, call `set_subtitles` with `picture.subtitles.map(subtitle_image)` when `fresh_subtitles` is true or the renderer is new. The render state has a flag for the second case: `RenderingSetup` sets it, the call clears it. `needs_draw` gets "`fresh_subtitles` or the flag". An error goes to `log_render_error`.
- [x] **Step 7: Check** `cargo clippy -p koma-viewer --all-targets` and `cargo test -p koma-viewer`. Expected: pass, with no dead-code mark left. Update the README (keys, sidecars, structure, `--measure`).
- [x] **Step 8: Commit** `feat(viewer): show subtitles over the film`

### Task 9: End-to-end check, measurements and documents (Close)

**Files:**
- Modify: `docs/progress.md`, `docs/roadmap.md`, `docs/testing/performance.md`, `docs/verify-register.md`, `docs/architecture/overview.md` (only if it does not match the new pass), the step 6 design (**[Call]** outcomes only), this plan's checkboxes

- [x] **Step 1: Synthetic clips.** In a normal window, play `subs-ass-font.mkv`, `subs-bitmap.mkv`, `subs-movtext.mp4`, and a copy of a clip with SRT, ASS and MicroDVD sidecars, once with hardware decoding and once with `--no-hw`. Check: every track appears and disappears; `C`, `[`, `]`, `S`, `Y` and `B` work while paused; resizing stretches and then sharpens the text; glass and glow behave as before.
- [ ] **Step 2: Real files.** With the owner's films, seek into the middle of long PGS, VobSub and DVB cues in Matroska and MPEG-TS and note whether they appear (**V-109**). Check real legacy text files where there are any (**V-96**). Describe films only by format. What no file covers stays open in the register.
- [x] **Step 3: Measure** on both GPUs, three runs each, one GPU at a time: `measure sub` against `measure pq`, the `set_subtitles` times of Task 5, and `koma-viewer --measure 8` on a 4K film with a typeset ASS track and with a full-frame bitmap track. Compare the UI thread's p99 with the 2 ms budget and with a run without subtitles, and record the typeset ASS render time (spec §7).
- [x] **Step 4: Decide from the numbers.** If real full-frame bitmaps come late or break the UI budget, record a deferred finding with the numbers and propose scaling them on the GPU as its own change; do not build it here.
- [x] **Step 5: Prepare V-97** for the owner: the exact command, the keys, and what to judge (white, yellow, outline and box, in three sizes, over bright and dark scenes). V-97 stays open until the owner has looked.
- [x] **Step 6: Update the documents:** performance results; register rows V-96, V-97 and V-109; progress (step 6d, deferred findings); roadmap (step 6 done except the owner's check).
- [ ] **Step 7: Run** `cargo xtask ci --base origin/main` and commit `docs(subs): close step 6d`

Step 2 was not run: only synthetic and repository clips were used, so V-96 and V-109 stay open. The gate of step 7 is the coordinator's.

## Rulings
Decisions the spec leaves open, or where this plan differs from it. Each is a **[Call]** until the owner or the coordinator changes it.

1. **`Renderer::set_subtitles` instead of a field in `Output` (differs from spec §6.6).** `draw` has no queue to upload with, and the viewer draws the same subtitles many times. With a call that lasts until the next one, no draw signature changes.
2. **The upload box is computed in the renderer.** Only the renderer knows what its texture holds, because the player's canvases rotate.
3. **A canvas of another size is stretched over the whole target.** When the window's shape changes, text is slightly distorted until the new canvas arrives. Fitting it instead would need the old layout and helps only for those pictures.
4. **The filter mixes premultiplied encoded samples.** At equal sizes it changes nothing; while stretching it avoids fringes at soft edges.
5. **Blending is fixed-function,** so the picture needs no copy. Whether the 16-bit float target keeps the result within one output code is what Task 2's test checks.
6. **No picture, no subtitles.** Before the first frame the renderer clears to black, as today.
7. **A `.sub` file is judged by its whole decoded head** (the first 4096 bytes), parsed by the existing parser with a
   stand-in frame rate. Only a `Malformed` result, or no text, refuses it, so one usable line anywhere in the head is
   enough.
8. **The title shows position, language and flags, the delay when it is not zero, and a failure.** It does not show the track's own title. Nothing of it is logged.
9. **The delay has no limit in the viewer.** It is a development tool; the real control is designed in step 11.
10. **READMEs change with their crate; all files in `docs/` change in Task 9.** 6d-1 therefore merges without a progress entry, and its pull request says so. AGENTS.md §2 asks for one in every pull request, so the coordinator may add it to 6d-1 instead.
