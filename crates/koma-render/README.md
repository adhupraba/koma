# koma-render

Koma's video renderer: it turns decoded frames into the picture on screen with correct colour, scaling, HDR tone
mapping to SDR and dithering ([step 5 design](../../docs/superpowers/specs/2026-12-13-koma-render-step5-design.md)).
Phase 1 draws video in the one layer that Slint shows ([ADR-0025](../../docs/adr/0025-video-and-ui-composition.md)).

## Purpose
Every decision the renderer takes is a pure Rust function in `f64`; the GPU passes only apply the values these functions
give, and the GPU output is tested against them ([ADR-0045](../../docs/adr/0045-gpu-code-tested-against-a-reference.md)).
Step 5a starts with the `colour` module; the transfer curves, tone mapping, layout and the GPU side follow
([5a plan](../../docs/superpowers/plans/2026-12-13-phase1-step5a-koma-render.md)).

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

## Invariants
- The guesses (step 5 design, section 5.2), where high definition means at least 1280 samples wide or more than 576 rows
  high: matrix BT.2020 with BT.2020 primaries, else BT.709 in high definition and BT.601 below it; primaries BT.709 in high
  definition, else BT.601 PAL at 576 rows, BT.601 NTSC at 480 or 486 rows, and BT.709 otherwise; transfer BT.1886; range
  limited; chroma left in 4:2:0 and 4:2:2. Matrices Koma does not apply (`Identity`, `ICtCp`, `Other`) get the guess for the size,
  BT.2020 constant luminance gets the non-constant matrix, and `Other` primaries and transfers get the unstated guess.
- The crate does not log. A caller that reports a guess compares `Resolved` with the stream's description.
- Siting is 0 in every direction the format does not subsample: 4:4:4 is always centred, 4:2:2 always vertically.
- Every row of every gamut matrix sums to 1, so white stays white. The matrices are constants; the tests derive them again from
  the chromaticities of ITU-T H.273 and compare to 1e-12.
- `#![deny(unsafe_code)]` with no `allow` in step 5a; the hardware interop module of step 5b will be the one exception
  ([ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md)). Depends on `koma-core` only so far.

## How to test
`cargo test -p koma-render`: unit tests in each module. The colour tests check each guess with the frame shape that
triggers it, the matrices against the published values of ITU-R BT.601, BT.709, BT.2020 and BT.2407, and the range scales
at 8, 10 and 12 bits.
