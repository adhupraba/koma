//! Ambient light (step 5 design, section 7.5): the 48 × 24 copy of the picture that the convert pass sums and the
//! ambient sum pass averages, and the glow the scale pass draws from it in the letterbox bars. Every decision is a pure
//! function here; the shaders only count, average and apply, and are tested against these functions and the `f64`
//! reference in `testing` (ADR-0045).

use crate::colour::Transfer;
use crate::transfer;
use crate::uniforms::CONVERT_TILE;

/// Cells of the ambient copy across and down; the whole picture is squeezed into them.
pub const AMBIENT_SIZE: (u32, u32) = (48, 24);

/// Cells of the ambient copy a convert tile overlaps at most in each direction, when every cell is at least
/// [`MIN_CELL_PIXELS`] wide and high: a 64-pixel tile spans at most five 16-pixel cells.
pub(crate) const TILE_CELLS: u32 = 5;

/// The smallest width and height of a cell, in pixels, for which the convert pass sums the copy itself.
const MIN_CELL_PIXELS: u32 = 16;

/// Fixed-point units per unit of light in the partial sums (2^16), so the error of an average is at most 2^-16.
#[cfg(test)]
pub(crate) const FIXED_POINT_SCALE: f64 = 65_536.0;

/// The caller's glow level clamped to 0 to 1, with NaN treated as 0 (off).
#[must_use]
pub(crate) fn level(raw: f32) -> f32 {
    if raw.is_nan() {
        0.0
    } else {
        raw.clamp(0.0, 1.0)
    }
}

/// Whether a clamped `level` draws a glow at all.
#[must_use]
pub(crate) fn glow_on(level: f32) -> bool {
    level > 0.0
}

/// Whether a draw remakes the copy: the glow is on and the copy is out of date (`stale`: a frame was uploaded or the
/// glow was off since the copy was made) or the draw shows a new frame.
#[must_use]
pub(crate) fn copy_needed(on: bool, stale: bool, new_frame: bool) -> bool {
    on && (stale || new_frame)
}

/// Whether the convert pass sums the copy of a `size` picture into per-tile partial sums: every cell is then at least
/// 16 pixels in each direction, so a tile overlaps at most [`TILE_CELLS`] × [`TILE_CELLS`] cells. Smaller crops are
/// summed by the ambient sum pass reading the converted picture itself.
#[must_use]
pub(crate) fn sums_in_convert(size: (u32, u32)) -> bool {
    size.0 >= AMBIENT_SIZE.0 * MIN_CELL_PIXELS && size.1 >= AMBIENT_SIZE.1 * MIN_CELL_PIXELS
}

/// The number of `vec4<u32>` partial sums of a `size` picture: one per convert tile and cell it may overlap.
#[must_use]
pub(crate) fn partial_sums(size: (u32, u32)) -> u64 {
    u64::from(size.0.div_ceil(CONVERT_TILE))
        * u64::from(size.1.div_ceil(CONVERT_TILE))
        * u64::from(TILE_CELLS * TILE_CELLS)
}

/// The glow's linear light for the enlarged copy `rgb` at `level` (clamped as [`level`] does): the mock-up draws the
/// copy at the level's opacity over black in sRGB-encoded values, so each channel is `decode(level · encode(c))`.
#[must_use]
pub fn glow(level: f32, rgb: [f64; 3]) -> [f64; 3] {
    let level = f64::from(self::level(level));
    rgb.map(|c| transfer::to_linear(Transfer::Srgb, level * transfer::srgb_encode(c)))
}

/// The cell of the copy that pixel `(x, y)` of a `size` picture belongs to: `(x · 48 / W, y · 24 / H)`.
#[cfg(test)]
pub(crate) fn cell_of(size: (u32, u32), pixel: (u32, u32)) -> (u32, u32) {
    (
        pixel.0 * AMBIENT_SIZE.0 / size.0,
        pixel.1 * AMBIENT_SIZE.1 / size.1,
    )
}

/// The pixel at the centre of `cell`, which a cell with no pixel of its own (pictures below 48 × 24) takes.
#[cfg(test)]
pub(crate) fn centre_pixel(size: (u32, u32), cell: (u32, u32)) -> (u32, u32) {
    (
        (2 * cell.0 + 1) * size.0 / (2 * AMBIENT_SIZE.0),
        (2 * cell.1 + 1) * size.1 / (2 * AMBIENT_SIZE.1),
    )
}

/// The weights of the cubic B-spline the scale pass enlarges the copy with, for the four taps around a sample at
/// fraction `t` past the second: smooth and never negative, so the glow has no ringing.
#[cfg(test)]
pub(crate) fn bspline(t: f64) -> [f64; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    let s = 1.0 - t;
    [
        s * s * s / 6.0,
        (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0,
        (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0,
        t3 / 6.0,
    ]
}

#[cfg(test)]
#[allow(clippy::float_cmp)] // clamped levels, a zero channel and the copy's alpha are exact constants
mod tests {
    use koma_core::hw::SemiPlanarFormat;
    use koma_core::{
        ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries, ColourRange,
        ColourTransfer, PixelFormat,
    };

    use super::*;
    use crate::colour::Matrix;
    use crate::frame::SourceFrame;
    use crate::layout;
    use crate::renderer::{Encoding, FrameTiming, Output, Renderer, Scaler};
    use crate::testing::{
        OwnedFrame, OwnedSemiPlanarFrame, device, make_rgba8_target, read_rgba8, read_rgba16f,
        reference_ambient, reference_glow, renderer, rgb_to_yuv_codes,
    };

    const NEW: FrameTiming = FrameTiming {
        new: true,
        ..FrameTiming::REPEAT
    };

    #[test]
    fn glow_matches_the_mock_up_blend() {
        // decode(level · encode(c)) with the sRGB curves, computed independently in double precision.
        let cases: [(f32, f64, f64); 10] = [
            (0.0, 0.18, 0.0),
            (0.3, 0.18, 0.017_050_083_508_843_05),
            (0.5, 0.18, 0.043_480_912_060_281_714),
            (0.75, 0.18, 0.098_126_211_162_801_85),
            (1.0, 0.18, 0.18),
            (0.0, 1.0, 0.0),
            (0.3, 1.0, 0.073_238_961_780_893_81),
            (0.5, 1.0, 0.214_041_140_482_232_44),
            (0.75, 1.0, 0.522_521_553_968_391_8),
            (1.0, 1.0, 1.0),
        ];
        for (level, c, expected) in cases {
            for channel in glow(level, [c, c, c]) {
                assert!((channel - expected).abs() < 1e-12, "{level} {c}: {channel}");
            }
        }
        let mixed = glow(0.5, [0.18, 1.0, 0.0]);
        assert!((mixed[0] - 0.043_480_912_060_281_714).abs() < 1e-12);
        assert!((mixed[1] - 0.214_041_140_482_232_44).abs() < 1e-12);
        assert_eq!(mixed[2], 0.0);
    }

    #[test]
    fn level_clamps_and_rejects_nan() {
        assert_eq!(level(-0.5), 0.0);
        assert_eq!(level(0.3), 0.3);
        assert_eq!(level(1.5), 1.0);
        assert_eq!(level(f32::NAN), 0.0);
        assert_eq!(level(f32::INFINITY), 1.0);
        assert_eq!(level(f32::NEG_INFINITY), 0.0);
        assert_eq!(glow(f32::NAN, [0.5; 3]), [0.0; 3]);
        assert_eq!(glow(2.0, [0.5; 3]), glow(1.0, [0.5; 3]));
        assert!(glow_on(0.3));
        assert!(!glow_on(0.0));
    }

    #[test]
    fn the_copy_is_remade_only_when_on_and_out_of_date() {
        assert!(copy_needed(true, true, false));
        assert!(copy_needed(true, false, true));
        assert!(copy_needed(true, true, true));
        assert!(!copy_needed(true, false, false));
        assert!(!copy_needed(false, true, true));
    }

    #[test]
    fn every_pixel_belongs_to_one_cell() {
        for size in [(3840, 2160), (1920, 800)] {
            // Cells are separable: count the pixels per column of cells and per row of cells.
            let mut columns = [0_u32; AMBIENT_SIZE.0 as usize];
            let mut previous = 0;
            for x in 0..size.0 {
                let (cx, _) = cell_of(size, (x, 0));
                assert!(cx == previous || cx == previous + 1, "{size:?} x {x}");
                previous = cx;
                columns[cx as usize] += 1;
            }
            assert_eq!(previous, AMBIENT_SIZE.0 - 1);
            let mut rows = [0_u32; AMBIENT_SIZE.1 as usize];
            previous = 0;
            for y in 0..size.1 {
                let (_, cy) = cell_of(size, (0, y));
                assert!(cy == previous || cy == previous + 1, "{size:?} y {y}");
                previous = cy;
                rows[cy as usize] += 1;
            }
            assert_eq!(previous, AMBIENT_SIZE.1 - 1);
            let total: u32 = rows
                .iter()
                .map(|r| columns.iter().map(|c| c * r).sum::<u32>())
                .sum();
            assert_eq!(total, size.0 * size.1);
            assert!(columns.iter().chain(&rows).all(|&n| n >= 16), "{size:?}");
        }
        assert_eq!(cell_of((1920, 800), (1919, 799)), (47, 23));
        assert_eq!(cell_of((1920, 800), (40, 34)), (1, 1));
        assert_eq!(cell_of((1920, 800), (39, 33)), (0, 0));
    }

    #[test]
    fn tiny_frames_fill_every_cell() {
        for size in [(1, 1), (40, 20)] {
            let mut owned = vec![false; (AMBIENT_SIZE.0 * AMBIENT_SIZE.1) as usize];
            for y in 0..size.1 {
                for x in 0..size.0 {
                    let (cx, cy) = cell_of(size, (x, y));
                    owned[(cy * AMBIENT_SIZE.0 + cx) as usize] = true;
                }
            }
            assert!(owned.contains(&false), "{size:?} has cells without a pixel");
            for cy in 0..AMBIENT_SIZE.1 {
                for cx in 0..AMBIENT_SIZE.0 {
                    let (x, y) = centre_pixel(size, (cx, cy));
                    assert!(x < size.0 && y < size.1, "{size:?} cell ({cx}, {cy})");
                }
            }
        }
        assert_eq!(centre_pixel((1, 1), (47, 23)), (0, 0));
        assert_eq!(centre_pixel((40, 20), (0, 0)), (0, 0));
        assert_eq!(centre_pixel((40, 20), (5, 3)), (4, 2));
        assert_eq!(centre_pixel((40, 20), (47, 23)), (39, 19));
        // In a large picture the centre pixel of a cell belongs to it.
        assert_eq!(centre_pixel((3840, 2160), (3, 5)), (280, 495));
        assert_eq!(cell_of((3840, 2160), (280, 495)), (3, 5));
    }

    #[test]
    fn sums_in_convert_threshold() {
        assert!(sums_in_convert((768, 384)));
        assert!(sums_in_convert((3840, 2160)));
        assert!(!sums_in_convert((767, 384)));
        assert!(!sums_in_convert((768, 383)));
        assert_eq!(partial_sums((3840, 2160)), 60 * 34 * 25);
        assert_eq!(partial_sums((1, 1)), 25);
    }

    #[test]
    fn bspline_weights_sum_to_one() {
        for step in 0..=16 {
            let t = f64::from(step) / 16.0;
            let w = bspline(t);
            assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-12, "t {t}");
            assert!(w.iter().all(|&x| x >= 0.0), "t {t}");
        }
        let at = |t: f64, expected: [f64; 4]| {
            for (w, e) in bspline(t).into_iter().zip(expected) {
                assert!((w - e).abs() < 1e-12, "t {t}: {w} vs {e}");
            }
        };
        at(0.0, [1.0 / 6.0, 4.0 / 6.0, 1.0 / 6.0, 0.0]);
        at(0.5, [1.0 / 48.0, 23.0 / 48.0, 23.0 / 48.0, 1.0 / 48.0]);
        at(
            0.25,
            [27.0 / 384.0, 235.0 / 384.0, 121.0 / 384.0, 1.0 / 384.0],
        );
    }

    fn sdr_colour() -> ColourDescription {
        ColourDescription {
            matrix: ColourMatrix::Bt709,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt709,
            transfer: ColourTransfer::Bt709,
            chroma: ChromaLocation::Left,
        }
    }

    /// A 10-bit 4:2:0 picture with colour gradients across the frame and fine texture inside every cell.
    fn busy_frame(width: u32, height: u32) -> OwnedFrame {
        let rgb = |x: u32, y: u32| {
            let (u, v) = (
                f64::from(x) / f64::from(width),
                f64::from(y) / f64::from(height),
            );
            let texture = f64::from((x * 7 + y * 13) % 23) / 23.0 * 0.08;
            [
                0.1 + 0.7 * u + texture,
                0.1 + 0.6 * v + texture,
                0.5 - 0.3 * u + texture,
            ]
        };
        let mut frame = OwnedFrame::new(PixelFormat::Yuv420p10, width, height, sdr_colour(), 0);
        for y in 0..height {
            for x in 0..width {
                frame.set_sample(
                    0,
                    x,
                    y,
                    rgb_to_yuv_codes(rgb(x, y), Matrix::Bt709, false, 10)[0],
                );
            }
        }
        for cy in 0..height.div_ceil(2) {
            for cx in 0..width.div_ceil(2) {
                let codes = rgb_to_yuv_codes(rgb(cx * 2, cy * 2), Matrix::Bt709, false, 10);
                frame.set_sample(1, cx, cy, codes[1]);
                frame.set_sample(2, cx, cy, codes[2]);
            }
        }
        frame
    }

    fn glow_output(scaler: Scaler, ambient: f32, frame: FrameTiming) -> Output<'static> {
        Output {
            ambient,
            frame,
            ..Output::new(scaler, Encoding::Srgb8)
        }
    }

    fn draw(renderer: &mut Renderer, target: &wgpu::Texture, output: Output<'_>) -> Vec<[u8; 4]> {
        let (device, queue) = device();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.draw(device, &mut encoder, target, output).unwrap();
        queue.submit([encoder.finish()]);
        read_rgba8(device, queue, target)
    }

    fn copy_of(renderer: &Renderer) -> Vec<[f32; 4]> {
        let (device, queue) = device();
        read_rgba16f(device, queue, renderer.ambient_copy_for_test())
    }

    /// Each texel of the copy is the reference average within the fixed point's 2^-16 and one step of the 16-bit float
    /// it is stored in (2^-10 of the value; a GPU may truncate instead of rounding), plus `inputs` for the rounding of
    /// what was summed.
    fn assert_copy_near(actual: &[[f32; 4]], expected: &[[f64; 3]], inputs: f64, label: &str) {
        assert_eq!(actual.len(), expected.len());
        for (cell, (gpu, cpu)) in actual.iter().zip(expected).enumerate() {
            for c in 0..3 {
                let tolerance = 1.0 / FIXED_POINT_SCALE + cpu[c] / 1024.0 + inputs;
                let (g, e) = (gpu[c], cpu[c]);
                let diff = (f64::from(g) - e).abs();
                assert!(diff <= tolerance, "{label} cell {cell} ch {c}: {g} vs {e}");
            }
            assert_eq!(gpu[3], 1.0);
        }
    }

    /// The count words of the ambient partial sums add up to every pixel of the visible crop exactly.
    fn assert_partial_counts(renderer: &Renderer, size: (u32, u32)) {
        let partials = renderer.partial_sums_for_test();
        assert_eq!(
            partials.len() as u64,
            partial_sums(size) * 4,
            "{size:?} partial words"
        );
        let total: u64 = partials
            .chunks_exact(4)
            .map(|cell| u64::from(cell[3]))
            .sum();
        assert_eq!(
            total,
            u64::from(size.0) * u64::from(size.1),
            "{size:?} counted pixels"
        );
    }

    #[test]
    fn ambient_copy_is_the_exact_box_average() {
        let (device, queue) = device();
        let mut renderer = renderer();
        let target = make_rgba8_target(device, 64, 32);
        let on = glow_output(Scaler::Bilinear, 0.5, NEW);
        // The two crops at or above 768 × 384 are summed in the convert pass (cells just over 16 pixels, so a tile
        // overlaps five cells each way, and cells of about 21 × 18 pixels), the small ones by the sum pass from the
        // converted picture, whose 16-bit floats hold each summed pixel within one step, at most 2^-10 of light.
        for (size, inputs) in [
            ((776, 392), 0.0),
            ((1000, 420), 0.0),
            ((700, 300), 1.0 / 1024.0),
            ((40, 20), 1.0 / 1024.0),
        ] {
            let frame = busy_frame(size.0, size.1);
            renderer.upload(device, queue, &frame.as_source()).unwrap();
            let _ = draw(&mut renderer, &target, on);
            let expected = reference_ambient(&frame.as_source());
            assert_copy_near(&copy_of(&renderer), &expected, inputs, &format!("{size:?}"));
            if sums_in_convert(size) {
                assert_partial_counts(&renderer, size);
            }
        }
        // The semi-planar convert sums its visible crop only, not the coded padding around it.
        let planar = busy_frame(800, 400);
        let semi = OwnedSemiPlanarFrame::from_planar_with_padding(
            SemiPlanarFormat::P010,
            &planar,
            (816, 416),
            (8, 8),
            [1023, 1023, 1023],
            0,
        );
        renderer
            .upload_semi_planar(device, queue, &semi.as_semi_planar())
            .unwrap();
        let _ = draw(&mut renderer, &target, on);
        let expected = reference_ambient(&planar.as_source());
        assert_copy_near(&copy_of(&renderer), &expected, 0.0, "semi-planar");
        assert_partial_counts(&renderer, (800, 400));
    }

    /// The bars of the linear picture the scale pass drew from `source`, whose reference ambient copy is `copy`, into a
    /// `size` target match the reference glow at `level` within the fixed point's 2^-16 and one 16-bit float step
    /// each of the copy and of the drawn picture.
    fn assert_bars_glow(
        renderer: &Renderer,
        source: &SourceFrame<'_>,
        copy: &[[f64; 3]],
        size: (u32, u32),
        level: f32,
        label: &str,
    ) {
        let (device, queue) = device();
        let scaled = read_rgba16f(device, queue, renderer.scaled_texture().unwrap());
        let rect =
            layout::letterbox((source.width, source.height), source.sample_aspect, size).unwrap();
        let mut bars = 0;
        for y in (0..size.1).filter(|y| !(rect.y..rect.y + rect.height).contains(y)) {
            for x in 0..size.0 {
                let expected = reference_glow(copy, size, level, x, y);
                let gpu = scaled[(y * size.0 + x) as usize];
                for c in 0..3 {
                    let tolerance = 1.0 / FIXED_POINT_SCALE + expected[c] * 3.0 / 1024.0;
                    let (g, e) = (gpu[c], expected[c]);
                    let diff = (f64::from(g) - e).abs();
                    assert!(diff <= tolerance, "{label} ({x}, {y}) ch {c}: {g} vs {e}");
                    assert!(expected[c] > 1e-4, "{label}: the test picture must glow");
                }
                bars += 1;
            }
        }
        assert_eq!(bars, size.0 * (size.1 - rect.height), "{label}");
    }

    #[test]
    fn glow_in_the_bars_matches_reference() {
        let (device, queue) = device();
        let mut renderer = renderer();
        // The smallest 16:9 crop summed in the convert pass, into 16:10 with bars of 8 rows.
        let frame = busy_frame(768, 432);
        let source = frame.as_source();
        let size = (256, 160);
        let target = make_rgba8_target(device, size.0, size.1);
        renderer.upload(device, queue, &source).unwrap();
        // The reference copy walks every source pixel, so it is made once for both scalers.
        let copy = reference_ambient(&source);
        for scaler in [Scaler::Bilinear, Scaler::Bicubic] {
            let _ = draw(&mut renderer, &target, glow_output(scaler, 0.5, NEW));
            assert_bars_glow(&renderer, &source, &copy, size, 0.5, &format!("{scaler:?}"));
        }
    }

    #[test]
    fn glow_off_leaves_black_bars_and_the_picture() {
        let (device, queue) = device();
        let mut renderer = renderer();
        // The smallest crop summed in the convert pass, which the partial sums below need.
        let frame = busy_frame(768, 384);
        let size = (96, 64);
        let target = make_rgba8_target(device, size.0, size.1);
        renderer.upload(device, queue, &frame.as_source()).unwrap();
        // The picture is 48 rows high, between bars of 8 rows.
        let picture = 8 * 96..56 * 96;
        let plain = draw(
            &mut renderer,
            &target,
            glow_output(Scaler::Bilinear, 0.0, NEW),
        );
        assert!(
            plain[..picture.start]
                .iter()
                .chain(&plain[picture.end..])
                .all(|px| *px == [0, 0, 0, 255])
        );
        // With the glow off the convert pass sums nothing.
        assert!(
            renderer
                .partial_sums_for_test()
                .iter()
                .all(|&word| word == 0)
        );
        let glowing = draw(
            &mut renderer,
            &target,
            glow_output(Scaler::Bilinear, 1.0, FrameTiming::REPEAT),
        );
        assert!(glowing[..picture.start].iter().all(|px| px[0] > 0));
        assert_eq!(glowing[picture.clone()], plain[picture]);
        // A crop of 768 × 384 is summed in the convert pass.
        assert!(
            renderer
                .partial_sums_for_test()
                .iter()
                .any(|&word| word != 0)
        );
        let again = draw(
            &mut renderer,
            &target,
            glow_output(Scaler::Bilinear, f32::NAN, FrameTiming::REPEAT),
        );
        assert_eq!(again, plain);
    }

    #[test]
    fn glow_switched_on_while_paused_appears_on_the_next_draw() {
        let (device, queue) = device();
        let mut renderer = renderer();
        let size = (256, 160);
        let target = make_rgba8_target(device, size.0, size.1);
        let first = busy_frame(768, 384);
        renderer.upload(device, queue, &first.as_source()).unwrap();
        let _ = draw(
            &mut renderer,
            &target,
            glow_output(Scaler::Bicubic, 0.75, NEW),
        );
        // A new frame drawn with the glow off, then the glow switched on while it stays on screen.
        let mut second = busy_frame(768, 384);
        second.fill_plane(0, 700);
        let source = second.as_source();
        renderer.upload(device, queue, &source).unwrap();
        let _ = draw(
            &mut renderer,
            &target,
            glow_output(Scaler::Bicubic, 0.0, NEW),
        );
        let _ = draw(
            &mut renderer,
            &target,
            glow_output(Scaler::Bicubic, 0.75, FrameTiming::REPEAT),
        );
        let copy = reference_ambient(&source);
        assert_copy_near(
            &copy_of(&renderer),
            &copy,
            1.0 / 1024.0,
            "copy made on that draw",
        );
        assert_bars_glow(
            &renderer,
            &source,
            &copy,
            size,
            0.75,
            "switched on while paused",
        );
    }
}
