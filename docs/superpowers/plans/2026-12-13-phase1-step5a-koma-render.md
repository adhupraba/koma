# Phase 1 step 5a — `koma-render` core and the development window — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Software-decoded frames reach the screen with correct colour, HDR tone-mapped to SDR, scaled and dithered, in a bare window
that `cargo run -p koma-viewer -- <file>` opens.

**Architecture:** Every decision is pure Rust in `koma-render` (`colour`, `transfer`, `tonemap`, `layout`, `uniforms`), and the same
functions in `f64` are the reference the GPU output is tested against. The GPU side is three passes (convert, scale, output) driven by
uniform values, so one pipeline serves every stream. `koma-player` turns a `VideoFrame` into a `SourceFrame`; `koma-viewer` owns the
device, hands it to Slint and draws in the before-rendering notifier.

**Tech Stack:** Rust 1.95.0; wgpu 30.0.2; Slint ~1.19.1 (Skia renderer, winit backend, `unstable-wgpu-30`, `unstable-winit-030`) in
`koma-viewer` only; `thiserror` 2. Lavapipe (`mesa-vulkan-drivers`) in Linux CI.

**Spec:** [step 5 design](../specs/2026-12-13-koma-render-step5-design.md), sections 1 to 5 and 8 to 9; ADR-0005, 0019, 0025.

## Global Constraints
- `koma-render` depends on `koma-core`, wgpu and `thiserror` only, makes no Slint calls and has no FFmpeg types; `#![deny(unsafe_code)]`
  with no `allow` in 5a; `#![deny(missing_docs)]`.
- `koma-viewer` is `publish = false`, built by no package, and `#![forbid(unsafe_code)]`. No package format, manifest or packaging
  workflow changes in 5a.
- Colour values follow the standards: `Kr, Kb` = BT.601 (0.299, 0.114), BT.709 (0.2126, 0.0722), BT.2020 (0.2627, 0.0593). Limited
  range at `b` bits: luma `16·2^(b−8)` to `235·2^(b−8)`, chroma centred at `128·2^(b−8)` over `224·2^(b−8)`. Full range: luma over
  `2^b − 1`, chroma centred at `2^(b−1)`.
- Linear light: 1.0 is SDR white. SDR content puts its white at 1.0; PQ and HLG put 203 cd/m² at 0.9 (tone-map reference white) with
  the knee at 0.75, so the SDR peak 1.0 stands for 203 / 0.9 ≈ 225.6 cd/m².
- One command encoder per shown frame; textures, bind groups and staging only rebuilt when the frame's size or format or the target's size
  changes. No allocation per frame in Koma's code (V-67 covers wgpu's own).
- No colour, length or duration literal in a `.slint` file (ADR-0007): the viewer's `.slint` holds none.
- Logs never carry a path or a file name beyond the window title (ADR-0028).
- 100 % lines and regions, no missed or timed-out mutants. GPU tests run against a real adapter and fail (never skip) when none exists,
  except as ADR-0045 (Task 4) decides for macOS.
- Commits per AGENTS.md §6. Four pull requests, sized for the mutation budget (about 150 to 200 mutants each): 5a-1 Tasks 1 to 4, 5a-2
  Tasks 5 to 8, 5a-3 Tasks 9 to 12, 5a-4 Tasks 13 to 15. Each ends with `cargo xtask ci --base origin/main`, a whole-branch review and its
  record on the pull request.

## Review Focus
1. **The picture changes size mid-file** (a broadcast recording switching from 1080i to 576i). The textures follow, nothing stretches, no
   validation error. (Task 9)
2. **Odd sizes** such as 1919 × 1079 in 4:2:0, where the chroma planes round up. The right edge and bottom row are correct, not garbage
   or black. (Tasks 7 and 9)
3. **HDR metadata that lies:** `MaxCLL` of 0 or 100 000, a mastering maximum below 1 cd/m². Values outside 50 to 10 000 cd/m² count as
   absent and the next source of the peak is used. (Tasks 2 and 6)
4. **The window shrinks to almost nothing or is minimised** (0 × 0). No zero-sized texture, no wgpu error, and the picture is right
   again when it is restored. (Tasks 7 and 14)
5. **A frame Koma cannot show** (`PixelFormat::Other`) at the start or in the middle. The window shows black, one log line says so, and
   sound plays on; a later frame that can be shown is shown. (Tasks 9 and 14)

**Task procedure:** write the tests named in the task, see them fail, implement, run `cargo xtask ci`, tick the boxes, commit.

## Files

| File | Holds |
|---|---|
| `crates/koma-core/src/media.rs` | `ChromaLocation`, `HdrMetadata`, `MasteringDisplay`, `ContentLight` (Task 1) |
| `crates/koma-ffmpeg/src/formats.rs`, `src/ffi/frame.rs` | chroma location and HDR side data of a frame (Task 2) |
| `crates/koma-render/src/colour.rs` | guesses for unstated colour, matrices, range, gamut matrices |
| `crates/koma-render/src/transfer.rs` | transfer curves in `f64` |
| `crates/koma-render/src/tonemap.rs` | the source peak and the tone curve |
| `crates/koma-render/src/layout.rs` | the letterbox rectangle |
| `crates/koma-render/src/frame.rs` | `SourceFrame`, `RenderError` |
| `crates/koma-render/src/uniforms.rs` | the bytes the shaders read |
| `crates/koma-render/src/renderer.rs`, `src/textures.rs`, `src/shaders/*.wgsl` | the GPU side |
| `crates/koma-render/src/testing.rs` | test-only: device on any adapter, read-back, the whole-pixel `f64` reference |
| `crates/koma-player/src/picture.rs` | `VideoFrame` → `SourceFrame` (Task 13) |
| `crates/koma-viewer/src/{main.rs, viewer.rs, gpu.rs, window.rs}`, `ui/viewer.slint` | the development window (Task 14) |

## Pull request 5a-1: groundwork

### Task 1: colour data in `koma-core`
**Files:** Modify `crates/koma-core/src/media.rs`, `src/lib.rs` (re-exports), `crates/koma-core/README.md`.

**Produces:**
```rust
pub enum ChromaLocation { Unspecified, Left, Centre, TopLeft, Top, BottomLeft, Bottom }   // #[non_exhaustive], Default = Unspecified
pub struct ColourDescription { pub matrix, pub range, pub primaries, pub transfer, pub chroma: ChromaLocation }
pub struct Chromaticity { pub x: f32, pub y: f32 }
pub struct MasteringDisplay { pub red: Chromaticity, pub green: Chromaticity, pub blue: Chromaticity, pub white: Chromaticity,
                              pub min_nits: f32, pub max_nits: f32 }
pub struct ContentLight { pub max_cll: u16, pub max_fall: u16 }                            // cd/m²
pub struct HdrMetadata { pub mastering: Option<MasteringDisplay>, pub content_light: Option<ContentLight> }   // Copy, Default
```
- [ ] Tests: defaults are `Unspecified` and `None`; every existing constructor of `ColourDescription` in the workspace compiles with
  `chroma` (fix callers in `koma-ffmpeg`).
- [ ] Implement, run the gate, commit `feat(core): add chroma siting and HDR metadata`.

### Task 2: `koma-ffmpeg` reads them
**Files:** Modify `crates/koma-ffmpeg/src/formats.rs` (`chroma_location(u32) -> ChromaLocation`, `hdr(..)`), `src/ffi/frame.rs`,
`src/ffi/demux.rs` (stream colour gets `chroma` too), `tests/media/generate.sh`, `tests/media/generated.txt`, README.

**Produces:** `VideoFrame::colour()` fills `chroma`; `VideoFrame::hdr() -> HdrMetadata` from `AV_FRAME_DATA_MASTERING_DISPLAY_METADATA` and
`AV_FRAME_DATA_CONTENT_LIGHT_LEVEL` (`av_frame_get_side_data`, no allocation).
- [ ] `generate.sh` adds four clips, each 320 × 240, 1 s, 10 frames:
  `hdr10-meta.mkv` (HEVC Main 10, BT.2020/PQ, x265 `master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1)`,
  `max-cll=1000,400`), `hlg.mkv` (HEVC Main 10, BT.2020/`arib-std-b67`), `sd601.mp4` (H.264 720 × 576, `bt470bg`, no stated transfer),
  `chroma-centre.mkv` (H.264, `chroma_sample_location=center`).
- [ ] Tests: `chroma_location` maps every `AVChromaLocation` value and an unknown number to `Unspecified`; `hdr10-meta.mkv` gives
  `MasteringDisplay { max_nits: 1000.0, min_nits: 0.0001, red: (0.68, 0.32), .. }` and `ContentLight { max_cll: 1000, max_fall: 400 }`;
  `hlg.mkv` and `h264-aac.mp4` give `HdrMetadata::default()`; mastering `max_nits` outside 50 to 10 000 or a `MaxCLL` of 0 or above
  10 000 come back `None` (pure helper tested with rationals); `chroma-centre.mkv` gives `Centre`.
- [ ] Implement under the four FFI rules of `docs/testing/strategy.md` §4 (raw `u32` reads; rationals through `av_q2d`-free integer
  maths in pure code), run the gate, commit `feat(ffmpeg): read chroma siting and HDR metadata`.

### Task 3: probe the CI runners for a GPU adapter
**Files (branch `probe/gpu-adapters`, never merged):** `probe/Cargo.toml` (its own `[workspace]`), `probe/src/main.rs`,
`.github/workflows/gpu-probe.yml` (pull request, matrix of the three runners; Linux installs `mesa-vulkan-drivers`).
- [ ] The probe prints every adapter (`name`, `backend`, `device_type`), then on the first one creates a device, renders a full-screen
  triangle into `Rgba16Float`, reads an `R16Uint` texture with `textureLoad`, and copies an `Rgba8Unorm` result back. Exit 0 only if
  all of that works.
- [ ] Open a draft pull request, record each runner's output, close it and delete the branch.

### Task 4: ADR-0045 and ADR-0046
**Files:** Create `docs/adr/0045-gpu-code-tested-against-a-reference.md`, `docs/adr/0046-development-viewer-crate.md`; modify
`docs/adr/README.md`, `docs/testing/strategy.md` (§3 table: the golden-image row becomes "GPU reference"; §4 a paragraph for shaders),
`docs/verify-register.md` (close or open the macOS row), `docs/progress.md`.
- [x] ADR-0045 (refines ADR-0008), with Task 3's results: GPU tests compare read-back output with the `f64` reference instead of
  golden images; each shader branch and curve has such a test; these tests count toward the coverage of the Rust files that drive the GPU
  and run in the mutation gate. For macOS: if Task 3 found a working adapter, the same; if not, `xtask` excludes the files listed as
  "GPU-driving" in `coverage-exclusions.md` from coverage and mutants on that host only, and the exclusions check prints that rule.
- [x] ADR-0046 (refines ADR-0019): `koma-viewer`, its dependencies, that no package builds it, and that step 11 removes it.
- [x] Run the gate, commit `docs(adr): test GPU code against a reference`.

## Pull request 5a-2: the decisions, in pure Rust

### Task 5: `koma-render` and `colour`
**Files:** Create `crates/koma-render/{Cargo.toml, README.md, src/lib.rs, src/colour.rs}`; add the crate to the workspace members.

**Produces:**
```rust
pub struct Resolved { pub matrix: Matrix, pub full_range: bool, pub primaries: Primaries, pub transfer: Transfer, pub chroma: Siting }
pub enum Matrix { Bt601, Bt709, Bt2020 }                 pub enum Primaries { Bt601Pal, Bt601Ntsc, Bt709, Bt2020, DciP3, DisplayP3 }
pub enum Transfer { Bt1886, Srgb, Linear, Pq, Hlg }      pub struct Siting { pub x: f32, pub y: f32 }   // chroma offset in luma samples
pub fn resolve(colour: &ColourDescription, format: PixelFormat, width: u32, height: u32) -> Resolved;
pub fn yuv_to_rgb(matrix: Matrix) -> [[f64; 3]; 3];      // R'G'B' from Y' and centred Cb, Cr
pub fn normalise(full_range: bool, bits: u32) -> ([f64; 3], [f64; 3]);   // per-channel scale and offset
pub fn gamut_to_bt709(from: Primaries) -> [[f64; 3]; 3];  // linear RGB to linear BT.709, Bradford for DCI-P3's white
```
- [x] Tests (spec 5.2): unstated matrix and primaries at 1280 × 536 and 1440 × 576 → BT.709; 720 × 576 → `Bt601` matrix and PAL;
  720 × 486 and 720 × 480 → NTSC; 640 × 360 → `Bt601` matrix and BT.709 primaries; BT.2020 primaries → `Bt2020`; `Bt2020Cl` → `Bt2020`;
  `ICtCp`, `Identity` and `Other` → the guess for the size (my call; `koma-render` does not log); transfer unstated → `Bt1886`, `Bt709` → `Bt1886`; range unstated → limited; siting `Left` → (−0.5, 0) for 4:2:0
  and 4:2:2, unstated 4:4:4 → (0, 0), `TopLeft` → (−0.5, −0.5), `Centre` → (0, 0). The 4K sample's description (all unstated,
  3840 × 2160) resolves to BT.709 everything.
- [x] Tests: `yuv_to_rgb(Bt709)` row 0 is `[1, 0, 1.5748]`; 10-bit limited maps 64 → 0, 940 → 1, chroma 512 → 0 and 960 → 0.5;
  `gamut_to_bt709(Bt709)` is the identity within 1e-12; `gamut_to_bt709(Bt2020)` row 0 ≈ `[1.6605, −0.5876, −0.0728]` within 1e-4;
  every row of every gamut matrix sums to 1 within 1e-9 (white stays white, DCI-P3 included after adaptation).
- [x] Implement, gate, commit `feat(render): resolve colour descriptions`.

### Task 6: `transfer` and `tonemap`
**Files:** Create `src/transfer.rs`, `src/tonemap.rs`.

**Produces:** `transfer::to_linear(t: Transfer, v: f64) -> f64` (SDR curves to 1.0 = white; PQ to cd/m²; HLG to cd/m² for a 1000 cd/m²
display with γ = 1.2 on the luminance, so it takes RGB: `hlg_to_display(rgb: [f64; 3]) -> [f64; 3]`), `transfer::srgb_encode(l: f64) -> f64`,
`transfer::pq_inverse(nits: f64) -> f64`; `tonemap::source_peak(&HdrMetadata) -> f64` and
`tonemap::Curve::new(source_peak_nits: f64) -> Curve`, `Curve::apply(&self, rgb_nits: [f64; 3]) -> [f64; 3]` (out: linear, 1.0 = SDR peak).

The curve (spec 5.3, values pinned here): `REFERENCE_WHITE = 0.9`, `KNEE = 0.75`, `SDR_PEAK_NITS = 203.0 / 0.9`. Let
`m = max(r, g, b)` in cd/m². If `source_peak ≤ SDR_PEAK_NITS`: out = rgb / SDR_PEAK_NITS. Else, in PQ: `e = pq_inverse(m) / pq_inverse(peak)`,
`ks = pq_inverse(KNEE · SDR_PEAK_NITS) / pq_inverse(peak)`, `em = pq_inverse(SDR_PEAK_NITS) / pq_inverse(peak)`; below `ks` keep `e`,
above it a rational shoulder (BT.2390's Hermite spline overshoots with a knee this close to the SDR peak) with
`t = (e − ks) / (1 − ks)` and `s = (1 − ks) / (em − ks)`: `ks + (em − ks) · s·t / (1 + (s − 1)·t)`, which is monotonic, has slope 1 at
the knee and takes `e` = 1 to `em`; back through the PQ EOTF (of that value times `pq_inverse(peak)`) to cd/m², and every channel is scaled by
`out_m / m`, then divided by `SDR_PEAK_NITS`.
- [x] Tests: PQ of 10 000 cd/m² is 1.0 and of 203 is 0.5806 (±1e-4, BT.2408); `to_linear(Pq, 0.5806)` ≈ 203; sRGB encode of 0.0031308 is
  0.04045 (±1e-6) at the joint; HLG of signal 0.75 on white gives 203 cd/m² (±1) at 1000 cd/m² (BT.2408); `source_peak`: `MaxCLL` 1000
  wins over mastering 4000, mastering alone 4000, neither → 1000 (values outside 50 to 10 000 cd/m² fall through); `Curve::new(1000)`
  maps 203 cd/m² white to 0.845 (±0.01), 300 → 0.930 and 600 → 0.983, keeps 0.5·knee unchanged; `Curve::new(4000)` maps 203 cd/m²
  to 0.842; `Curve::new(1000)` and `Curve::new(4000)` map their peak to 1.0 (±1e-6) and are monotonic over 0..=peak in 1 cd/m² steps;
  the curve keeps hue (channel ratios) of a saturated highlight; `Curve::new(100)` is the plain scale.
- [x] Implement, gate, commit `feat(render): add transfer curves and the tone curve`.

### Task 7: `layout` and `SourceFrame`
**Files:** Create `src/layout.rs`, `src/frame.rs`.

**Produces:**
```rust
pub struct Rect { pub x: u32, pub y: u32, pub width: u32, pub height: u32 }
pub fn letterbox(frame: (u32, u32), sample_aspect: (u32, u32), target: (u32, u32)) -> Option<Rect>;   // None for an empty target
pub struct Plane<'a> { pub data: &'a [u8], pub stride: usize }
pub struct SourceFrame<'a> { pub format: PixelFormat, pub width: u32, pub height: u32, pub planes: [Plane<'a>; 3],
                             pub sample_aspect: (u32, u32), pub colour: ColourDescription, pub hdr: HdrMetadata }
pub enum RenderError { UnsupportedFormat, PlaneMismatch { plane: usize }, EmptyTarget }   // thiserror, no user data
impl SourceFrame<'_> { pub fn check(&self) -> Result<(), RenderError>; }
```
- [x] Tests: 1920 × 1080 into 2560 × 1600 → `Rect { 0, 80, 2560, 1440 }`; anamorphic 720 × 576 at 64:45 (16:9, display 1024 × 576)
  into 1920 × 1080 → `Rect { 0, 0, 1920, 1080 }`, and at 16:15 (4:3, display 768 × 576) into 1920 × 1080 →
  `Rect { 240, 0, 1440, 1080 }` (centred, whole pixels); a 0:0 or 0:1 aspect counts as 1:1; target 0 × 0 → `None`; 1 × 1 target →
  a 1 × 1 rect; `check`: `Other` → `UnsupportedFormat`; a 1919 × 1079 4:2:0 frame needs 960 × 540 chroma (`div_ceil`), a shorter
  plane → `PlaneMismatch { plane: 1 }`; a stride below the row length → `PlaneMismatch`.
- [x] Implement, gate, commit `feat(render): add the letterbox and the source frame`.

### Task 8: `uniforms`
**Files:** Create `src/uniforms.rs`.

**Produces:** `pub(crate) fn convert_uniforms(r: &Resolved, bits: u32, chroma_shift: (u32, u32), curve: Option<&Curve>) -> [u8; CONVERT_SIZE]`,
`scale_uniforms(..)`, `output_uniforms(..)`: little-endian `f32`/`u32` laid out as the WGSL structs of Task 9 (16-byte aligned
`vec4`s, matrices as three `vec4` columns). Curve parameters travel as `ks`, `em`, `s` (the shoulder's slope), `pq(peak)` and whether it compresses; a `u32` selects the transfer.
- [x] Tests: a round trip that reads the bytes back into the values at their documented offsets for one resolved BT.2020 PQ stream; the
  size is a multiple of 16; no field overlaps (offsets checked against a table in the test).
- [x] Implement, gate, commit `feat(render): pack the shader parameters`.

## Pull request 5a-3: the GPU side

### Task 9: the convert pass
**Files:** Create `src/renderer.rs`, `src/textures.rs`, `src/shaders/convert.wgsl`, `src/testing.rs` (`#[cfg(test)]`); modify
`.github/workflows/ci.yml` and `scheduled.yml` (Linux: `mesa-vulkan-drivers` next to `libasound2-dev`), `Cargo.toml` (`wgpu = "=30.0.2"`).

**Produces:**
```rust
pub struct Renderer { .. }
impl Renderer {
    pub fn new(device: &wgpu::Device) -> Renderer;                       // pipelines, layouts; once per device
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &SourceFrame) -> Result<(), RenderError>;
    pub fn draw(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture,
                output: Output) -> Result<(), RenderError>;
}
pub struct Output { pub scaler: Scaler, pub encoding: Encoding }       // target size = target texture's size
pub enum Scaler { Bilinear, Bicubic }     pub enum Encoding { Srgb8 }
```
Planes are `R8Uint` (8-bit) or `R16Uint` textures read with `textureLoad`; chroma is interpolated bilinearly in the shader at the
siting offset, clamped at the edges. The pass writes linear BT.709 into an `Rgba16Float` texture of the source size. `upload` on a
`check` failure forgets the last frame, so `draw` clears to black.
- [ ] `testing.rs`: `device() -> (Device, Queue)` on the first adapter of the primary backends (`Backends::PRIMARY`: Vulkan, Metal, Dx12; panics with the adapter list when there is none),
  `render(frame, target_size, output) -> Vec<[u8; 4]>`, and `reference(frame, target_size, output) -> Vec<[u8; 4]>` composed from
  Tasks 5 to 7 plus the dither of Task 11 (until Task 11, `render` reads the `Rgba16Float` texture and the reference stops before encoding).
- [ ] Tests: colour bars (75 % EBU) at every `Matrix` × range × 8/10/12 bits × 4:2:0/4:2:2/4:4:4 match the reference within 1/1023 in
  linear; a one-pixel-wide red chroma column shows at the column the siting puts it (left versus centre); a 1919 × 1079 frame's last
  column and row match; uploading 1920 × 1080, then 720 × 576, then 1920 × 1080 gives each frame's own picture; `Other` clears to black.
- [ ] On the pull request's macOS `mutants` job, time device creation per test process (log it from the GPU test helper at
  `debug`, read the job log) and record it in ADR-0045's Consequences.
- [ ] Implement, gate, commit `feat(render): convert YUV frames on the GPU`.

### Task 10: transfer, tone map and gamut in the convert pass
**Files:** Modify `convert.wgsl`, `renderer.rs`.
- [ ] Tests (reference within 1/1023 in linear): ramps of 64 steps through `Bt1886`, `Srgb`, `Linear`, `Pq` (with `Curve::new(1000)`
  and `Curve::new(4000)`), `Hlg`; a BT.2020 frame of pure primaries lands on the soft-clipped BT.709 values: a negative channel is
  lifted toward the luminance until it is 0 and a channel above 1 is pulled toward it until it is 1, keeping luminance (`colour::soft_clip`,
  added to `colour.rs` with its own unit tests); a DCI-P3 white stays white.
- [ ] Implement, gate, commit `feat(render): linearise, tone-map and map the gamut`.

### Task 11: scale and output passes
**Files:** Create `src/shaders/scale.wgsl`, `src/shaders/output.wgsl`; modify `renderer.rs`.

Scale samples with `textureLoad` (no hardware filtering, so the reference matches): bilinear, or Catmull-Rom in two separable passes
through one more `Rgba16Float` texture; pixel centres at `+0.5`; clamp to the edge; outside the letterbox rectangle 0. Output encodes
with `srgb_encode` and adds `(ign(x, y) − 0.5) / 255` before rounding, `ign = fract(52.9829189 · fract(0.06711056·x + 0.00583715·y))`.
- [ ] Tests (8-bit output, at most 1 code value per channel and mean error at most 0.25 against `reference`): a zone plate scaled up
  1.5× and down 0.6× with each scaler; 1920 × 1080 into 2560 × 1600 with black bars at rows 0..80 and 1520..1600; a 1 × 1 target; a
  10-bit grey ramp across 1920 columns has no run of more than 12 equal output values (no banding); `draw` before any `upload` is all black.
- [ ] Implement, gate, commit `feat(render): scale, letterbox and encode the picture`.

### Task 12: measure the upload, and move it if needed
**Files:** Create `crates/koma-render/examples/measure.rs` (timestamp queries per pass, `upload` wall time, 4K 10-bit 4:2:0 synthetic
frame, 600 frames, p50/p99); modify `crates/koma-render/README.md`, `docs/testing/performance.md`.
- [ ] Run `cargo run --release -p koma-render --example measure` on the AMD panel (`DRI_PRIME=0`) and on the NVIDIA (`DRI_PRIME=1`);
  record both in the README and in performance.md under a dated heading.
- [ ] If `upload` p99 > 1 ms on the AMD: add `Staging` (a ring of mapped buffers, one slot per picture of `koma-player`'s frame queue,
  allocated when the film's size is known; `Staging::write(&SourceFrame) -> Slot` on the video thread, `Renderer::upload_staged(slot)`
  records the copy), with tests that a full ring refuses a write instead of allocating and that a slot's picture equals a direct upload.
  Otherwise record "UI thread uploads" with the numbers.
- [ ] Gate, commit `perf(render): measure the upload` (and `feat(render): stage uploads on the video thread` if built).

## Pull request 5a-4: the window

### Task 13: `koma-player` hands out a `SourceFrame`
**Files:** Create `crates/koma-player/src/picture.rs`; modify `Cargo.toml` (`koma-render`), `src/lib.rs`, README.

**Produces:** `pub fn source_frame(frame: &VideoFrame, sample_aspect: (u32, u32)) -> SourceFrame<'_>` (missing planes become empty
slices, so `check` reports them); `Playable` or the video track gives the sample aspect ratio (add it to the track's media information if
`koma-ffmpeg` does not yet expose it: `sample_aspect_ratio` of the stream, 0:1 when unknown).
- [ ] Tests on `h264-aac.mp4`, `hevc10-features.mkv` and `hdr10-meta.mkv`: format, size, plane lengths, colour (BT.2020/PQ) and HDR
  metadata come through; the result passes `check`.
- [ ] Implement, gate, commit `feat(player): describe pictures for the renderer`.

### Task 14: `koma-viewer`
**Files:** Create `crates/koma-viewer/{Cargo.toml, build.rs, README.md, ui/viewer.slint, src/main.rs, src/viewer.rs, src/gpu.rs,
src/window.rs}`; modify the workspace members, `docs/testing/coverage-exclusions.md` (`main.rs`, `build.rs`, `gpu.rs`, `window.rs`).

`viewer.rs` (all decisions, unit-tested):
```rust
pub enum Key { Space, Left, Right, Escape, Other }
pub struct Viewer { .. }
impl Viewer {
    pub fn new() -> Viewer;
    pub fn key_down(&mut self, key: Key, repeat: bool) -> Vec<Action>;   // at most 2 actions; reuse one Vec in the caller
    pub fn key_up(&mut self, key: Key) -> Vec<Action>;
    pub fn on_event(&mut self, event: &PlayerEvent);                      // keeps position, state, duration
    pub fn first_size(film: (u32, u32), sample_aspect: (u32, u32), work_area: (u32, u32)) -> (u32, u32);
    pub fn display_time(now: Instant, refresh_millihertz: Option<u32>) -> Instant;   // + one period; 60 Hz when unknown
}
pub enum Action { Send(Command), Close }
```
- [ ] Tests: Space toggles `Pause`/`Play` from the last state; Right sends `Scrub(position + 10 s)` while the key repeats and
  `Seek(last target)` on release, clamped to 0 and the duration; repeated presses accumulate from the last target, not the stale position;
  Escape → `Close`; `first_size` of 3840 × 2160 into 2560 × 1600 work area → 2048 × 1152, of 720 × 576 at 64:45 → 1024 × 576 (fits);
  `display_time` at 165 000 mHz adds 6.06 ms.
- [ ] `gpu.rs`: instance, default adapter for the window's surface, device with default limits, `WGPUConfiguration::Manual` (humble).
  `window.rs` (humble): loads `viewer.slint`, sets the title to the file name, maps Slint key events to `Key`, and in the
  before-rendering notifier calls `frame_at(Viewer::display_time(..))`, `source_frame`, `upload` when `fresh`, `draw` into the video
  texture (recreated at the window's physical size, `Rgba8Unorm`, given to the `Image` once per texture), submits, and requests another
  redraw while playing. A `RenderError` is logged once per kind with `tracing`.
- [ ] Slint arrives with this task: `deny.toml` gets the Royalty-free 2.0 exception for `slint` and the `i-slint-*` crates it pulls in
  (named one by one, never a GPL-3.0 allowance). On Linux, if the build finds fontconfig's library but not its `pkg-config` file (the case
  spike S1/S2 met), load it at run time with `fontique`'s `fontconfig-dlopen` feature as the spike did; CI installs what Slint's Linux
  build documents if a step fails without it.
- [ ] `main.rs`: `koma-viewer <file>`; opens the player as `koma-player/examples/play.rs` does; exit 2 without a file.
- [ ] Run it by hand on `hdr10-meta.mkv` and `h264-aac.mp4`: picture, sound, keys, resize, minimise and restore. Gate, commit
  `feat(viewer): play films in a bare window`.

### Task 15: measure, owner's check, docs
**Files:** Modify `docs/testing/performance.md`, `docs/progress.md`, `docs/roadmap.md` (step 5 status), the spec (values used), the
READMEs of every crate touched, `docs/verify-register.md` (V-67 note, V-69 stays), `docs/glossary.md` (tone mapping, letterbox,
chroma siting if missing).
- [ ] Measure the 4K sample in the viewer on both GPUs: GPU time of the three passes and UI-thread time per frame, p50/p99; record them
  against the budgets (GPU ≤ 3 ms p99 on the AMD 780M; UI thread ≤ 2 ms p99).
- [ ] Ask the owner (notify-send) to judge the 4K sample, an SDR film of their own and `hdr10-meta.mkv` on both displays; record the
  verdict and any change to `REFERENCE_WHITE` or `KNEE` in the spec and `tonemap.rs`.
- [ ] Gate, commit `docs: record step 5a results`.
