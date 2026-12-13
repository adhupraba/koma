# koma-render

Koma's video renderer: it turns decoded frames into the picture on screen with correct colour, scaling, HDR tone
mapping to SDR and dithering ([step 5 design](../../docs/superpowers/specs/2026-12-13-koma-render-step5-design.md)).
Phase 1 draws video in the one layer that Slint shows ([ADR-0025](../../docs/adr/0025-video-and-ui-composition.md)).

## Purpose
Every decision the renderer takes is a pure Rust function in `f64`; the GPU passes only apply the values these functions
give, and the GPU output is tested against them ([ADR-0045](../../docs/adr/0045-gpu-code-tested-against-a-reference.md)).
Step 5a has the `colour`, `transfer`, `tonemap`, `layout`, `frame` and crate-internal `uniforms` modules so far; the GPU side
follows ([5a plan](../../docs/superpowers/plans/2026-12-13-phase1-step5a-koma-render.md)).

## Public API
- `colour::resolve(colour, format, width, height) -> Resolved` — decides every part of a `ColourDescription`: what the stream leaves
  unstated is guessed as section 5.2 of the step 5 design says.
- `Resolved { matrix, full_range, primaries, transfer, chroma }` with `Matrix` (`Bt601`, `Bt709`, `Bt2020`), `Primaries`
  (`Bt601Pal`, `Bt601Ntsc`, `Bt709`, `Bt2020`, `DciP3`, `DisplayP3`), `Transfer` (`Bt1886`, `Srgb`, `Linear`, `Pq`, `Hlg`) and
  `Siting { x, y }` — the chroma samples' offset, in luma samples, from the centre of the luma samples each one covers.
- `colour::yuv_to_rgb(matrix)` — the 3 × 3 matrix from Y' and centred Cb, Cr to R'G'B', from the standard's `Kr` and `Kb`.
- `colour::normalise(full_range, bits)` — per-channel scale and offset from code values to Y' in 0 to 1 and centred chroma.
- `colour::gamut_to_bt709(primaries)` — linear RGB in the given primaries to linear BT.709; DCI-P3's white is adapted to
  D65 with the Bradford transform.
- `transfer::to_linear(transfer, v)` — a signal value to linear light: BT.1886 and sRGB with 1.0 for white, PQ in cd/m², HLG as
  scene light in 0 to 1 (negative inputs are clamped to 0, and PQ inputs above 1 are clamped to 1); `transfer::hlg_to_display(rgb)`
  adds the HLG system gamma 1.2 on the BT.2020 luminance for a 1000 cd/m² display; `transfer::srgb_encode(light)` (clamped to
  0 to 1) and `transfer::pq_inverse(nits)` (negative inputs clamped to 0) encode.
- `tonemap::source_peak(hdr)` — `MaxCLL`, else the mastering display's maximum, else 1000 cd/m²; values outside 50 to 10 000 cd/m²
  (inclusive) or non-finite values are ignored and fall through.
- `tonemap::Curve::new(source_peak_nits)` and `Curve::apply(rgb_nits)` — light in cd/m² to linear light where 1.0 is the SDR peak
  (`SDR_PEAK_NITS` = 203 / `REFERENCE_WHITE`); `REFERENCE_WHITE` 0.9 and `KNEE` 0.75 are the owner's starting values.
- `layout::letterbox(frame, sample_aspect, target) -> Option<Rect>` — the largest centred rectangle in whole physical pixels
  that keeps the display aspect ratio; returns `None` for an empty target or frame, treats a zero sample-aspect part as 1:1,
  and clamps each dimension to `1..=target`.
- `frame::{Plane, SourceFrame, RenderError}` and `SourceFrame::check(&self)` — borrowed software picture description and
  pre-upload validation against `koma_core::PixelFormat`'s plane shapes (`UnsupportedFormat`, `PlaneMismatch { plane }`,
  `EmptyTarget`).

## Invariants
- The guesses (step 5 design, section 5.2), where high definition means at least 1280 samples wide or more than 576 rows
  high: matrix BT.2020 with BT.2020 primaries, else BT.709 in high definition and BT.601 below it; primaries BT.709 in high
  definition, else BT.601 PAL at 576 rows, BT.601 NTSC at 480 or 486 rows, and BT.709 otherwise; transfer BT.1886; range
  limited; chroma left in 4:2:0 and 4:2:2. Matrices Koma does not apply (`Identity`, `ICtCp`, `Other`) get the guess for the size,
  BT.2020 constant luminance gets the non-constant matrix, and `Other` primaries and transfers get the unstated guess.
- The tone curve passes values up to the knee unchanged, then compresses with a rational shoulder on the largest channel in
  PQ space: monotonic, slope 1 at the knee, the source peak exactly at 1.0, the same factor on every channel so hue is kept.
  BT.2390's Hermite spline overshoots with a knee this close to the SDR peak (2026-12-13). A source peak at or below
  `SDR_PEAK_NITS` is only scaled.
- The crate does not log. A caller that reports a guess compares `Resolved` with the stream's description.
- Siting is 0 in every direction the format does not subsample: 4:4:4 is always centred, 4:2:2 always vertically.
- Every row of every gamut matrix sums to 1, so white stays white. The matrices are constants; the tests derive them again from
  the chromaticities of ITU-T H.273 and compare to 1e-12.
- `layout::letterbox` uses `u128` arithmetic so no `u32` input overflows, and every returned `Rect` satisfies
  `width >= 1`, `height >= 1`, `x + width <= target.0` and `y + height <= target.1`.
- `SourceFrame::check` rejects unsupported formats first, then zero width or height (as `PlaneMismatch { plane: 0 }`),
  then any plane whose stride is below one row of samples or whose slice ends before `(rows - 1) * stride + row_bytes`
  using checked arithmetic. `RenderError` messages carry no user data ([ADR-0028](../../docs/adr/0028-diagnostics-without-telemetry.md)).
- Crate-internal `uniforms` packs the convert (176 bytes), scale (32 bytes) and output (16 bytes) WGSL uniform blocks in
  little-endian `f32`/`u32` without `unsafe`, with 16-byte aligned `vec4` rows, column-major `mat3x3<f32>` matrices padded
  to 16-byte columns and zero-filled padding lanes.
- `#![deny(unsafe_code)]` with no `allow` in step 5a; the hardware interop module of step 5b will be the one exception
  ([ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md)). Depends on `koma-core` and `thiserror` so far.

## How to test
`cargo test -p koma-render`: unit tests in each module. The colour tests check each guess with the frame shape that
triggers it, the matrices against the published values of ITU-R BT.601, BT.709, BT.2020 and BT.2407, and the range scales
at 8, 10 and 12 bits. The transfer tests use the published values of SMPTE ST 2084, ITU-R BT.2100 and BT.2408; the tone
curve tests check reference white, the knee, the peak, monotonicity in 1 cd/m² steps and hue. The layout tests cover
letterboxing, pillarboxing, anamorphic sample aspect ratios, rounding, clamping and overflow; the frame tests check all
nine planar YUV formats, odd 4:2:0 chroma sizes, short planes, narrow or padded strides, stride overflow and error messages;
the uniform tests verify 16-byte-aligned non-overlapping offset tables, column-major matrix packing, a BT.2020 PQ round trip,
every transfer ID and scale mode, absent and non-compressing tone curves, and sRGB 8-bit output packing.
