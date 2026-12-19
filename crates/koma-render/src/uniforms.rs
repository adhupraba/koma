//! Uniform buffer byte packing for the GPU rendering passes (step 5 design, section 5.3).
//!
//! Every uniform block is laid out in little-endian IEEE-754 `f32` and `u32` values matching the WGSL `uniform`
//! address space alignment rules: 16-byte aligned `vec4` rows, 3 × 3 matrices packed column-major as three 16-byte
//! `vec4<f32>` columns (with `0.0` in the fourth lane), and total sizes rounded to a multiple of 16 bytes.
//!
//! ## Convert pass layout (`CONVERT_SIZE` = 224 bytes, 14 × 16 bytes)
//!
//! | Offset    | Size | WGSL type     | Contents                                                          |
//! |-----------|------|---------------|-------------------------------------------------------------------|
//! | `0..48`   | 48   | `mat3x3<f32>` | `yuv_to_rgb`, column-major (`[m[0][c], m[1][c], m[2][c], 0.0]`)   |
//! | `48..96`  | 48   | `mat3x3<f32>` | `gamut` to BT.709, column-major (fourth lane `0.0`)               |
//! | `96..112` | 16   | `vec4<f32>`   | `norm_scale`: `[scale[0], scale[1], scale[2], 0.0]`               |
//! | `112..128`| 16   | `vec4<f32>`   | `norm_offset`: `[offset[0], offset[1], offset[2], 0.0]`           |
//! | `128..144`| 16   | `vec4<f32>`   | `tonemap`: `[ks, em, slope, pq_peak]` or `[1.0; 4]` if none       |
//! | `144..160`| 16   | `vec4<f32>`   | `chroma_and_sdr`: `[chroma.x, chroma.y, SDR_PEAK_NITS, scale]`    |
//! | `160..176`| 16   | `vec4<u32>`   | `flags`: `[transfer_id, shift.0, shift.1, compresses]`            |
//! | `176..192`| 16   | `vec4<f32>`   | `chroma_bounds`: `[min_cx, min_cy, max_cx, max_cy]`               |
//! | `192..208`| 16   | `vec4<u32>`   | `crop_origin`: `[crop.left, crop.top, 0, 0]`                      |
//! | `208..224`| 16   | `vec4<u32>`   | `stats`: `[count_histogram, sum_ambient, tiles_x, 0]`             |
//!
//! `transfer_id` encodes [`crate::colour::Transfer`]: `Bt1886 = 0`, `Srgb = 1`, `Linear = 2`, `Pq = 3`, `Hlg = 4`.
//! `stats` is rewritten on every draw: `count_histogram` is `1` when the draw counts the PQ histogram, `sum_ambient` is
//! `1` when it sums the ambient copy into per-tile partial sums, and `tiles_x` is the number of [`CONVERT_TILE`] wide
//! tiles across the picture.
//!
//! ## Scale pass layout (`SCALE_SIZE` = 48 bytes, 3 × 16 bytes)
//!
//! | Offset   | Size | WGSL type   | Contents                                                            |
//! |----------|------|-------------|---------------------------------------------------------------------|
//! | `0..16`  | 16   | `vec4<u32>` | `[src_size.0, src_size.1, rect.x, rect.y]`                          |
//! | `16..32` | 16   | `vec4<u32>` | `[rect.width, rect.height, mode, 0]`                                |
//! | `32..48` | 16   | `vec4<u32>` | `glow`: `[ambient_level (f32 bits), glow_on, target.0, target.1]`   |
//!
//! `glow` is rewritten on every draw; the bicubic horizontal pass, which draws no bars, keeps it zero.
//!
//! ## Ambient sum pass layout (`AMBIENT_SUM_SIZE` = 16 bytes, 1 × 16 bytes)
//!
//! | Offset  | Size | WGSL type   | Contents                                                  |
//! |---------|------|-------------|-----------------------------------------------------------|
//! | `0..16` | 16   | `vec4<u32>` | `[width, height, tiles_x, direct]` of the converted picture |
//!
//! `direct` is `1` when the pass reads the converted picture itself instead of the convert pass's partial sums.
//!
//! ## Output pass layout (`OUTPUT_SIZE` = 16 bytes, 1 × 16 bytes)
//!
//! | Offset  | Size | WGSL type   | Contents                                       |
//! |---------|------|-------------|------------------------------------------------|
//! | `0..4`  | 4    | `u32`       | `encoding_id` (`OutputEncoding::Srgb8 = 0`)    |
//! | `4..8`  | 4    | `f32`       | `dither_scale` (`1.0 / 255.0` for `Srgb8`)     |
//! | `8..16` | 8    | `vec2<u32>` | zero padding (`[0, 0]`)                        |

use koma_core::hw::{CropRect, SemiPlanarFormat};

use crate::ambient;
use crate::colour::{self, Resolved, Transfer};
use crate::layout::Rect;
use crate::tonemap::{Curve, SDR_PEAK_NITS};

/// Byte size of the convert pass uniform buffer (14 × 16 bytes).
pub(crate) const CONVERT_SIZE: usize = 224;

/// Byte size of the scale pass uniform buffer (3 × 16 bytes).
pub(crate) const SCALE_SIZE: usize = 48;

/// Byte offset of the scale pass `glow` vector, rewritten on every draw.
pub(crate) const GLOW_OFFSET: usize = 32;

/// Byte size of the ambient sum pass uniform buffer (1 × 16 bytes).
pub(crate) const AMBIENT_SUM_SIZE: usize = 16;

/// Byte size of the output pass uniform buffer (1 × 16 bytes).
pub(crate) const OUTPUT_SIZE: usize = 16;

/// Byte offset of the convert pass `tonemap` vector, rewritten on every draw.
pub(crate) const TONEMAP_OFFSET: usize = 128;

/// Byte offset of the convert pass `flags.w` word (`compresses`), rewritten on every draw.
pub(crate) const COMPRESSES_OFFSET: usize = 172;

/// Byte offset of the convert pass `stats` vector, rewritten on every draw.
pub(crate) const STATS_OFFSET: usize = 208;

/// Width and height in pixels of the tile one convert workgroup converts (step 5 design, section 7.4).
pub(crate) const CONVERT_TILE: u32 = 64;

/// Which resampling mode the scale shader runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum ScaleMode {
    /// Single-pass software bilinear scaling via `textureLoad`.
    Bilinear = 0,
    /// Horizontal Catmull-Rom bicubic pass.
    BicubicHorizontal = 1,
    /// Vertical Catmull-Rom bicubic pass.
    BicubicVertical = 2,
}

/// Which transfer encoding and quantisation step the output shader writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum OutputEncoding {
    /// 8-bit sRGB target, dithered by one 8-bit step (`1.0 / 255.0`).
    Srgb8 = 0,
}

/// Narrows an `f64` reference value to `f32` for GPU uniform upload.
#[allow(clippy::cast_possible_truncation)] // GPU uniforms are IEEE-754 binary32; the f64 reference holds extra precision.
fn to_f32(value: f64) -> f32 {
    value as f32
}

fn vec4_f32(values: [f32; 4]) -> [u8; 16] {
    let words = values.map(f32::to_le_bytes);
    let mut out = [0_u8; 16];
    out.copy_from_slice(words.as_flattened());
    out
}

fn vec4_u32(values: [u32; 4]) -> [u8; 16] {
    let words = values.map(u32::to_le_bytes);
    let mut out = [0_u8; 16];
    out.copy_from_slice(words.as_flattened());
    out
}

fn mat3_col(matrix: [[f64; 3]; 3], col: usize) -> [u8; 16] {
    vec4_f32([
        to_f32(matrix[0][col]),
        to_f32(matrix[1][col]),
        to_f32(matrix[2][col]),
        0.0,
    ])
}

/// Scale factor converting normalized GPU texel values (`[0.0, 1.0]`) back into integer sample codes.
///
/// - `Nv12` (`R8Unorm` / `Rg8Unorm`): multiplies by `255.0` to recover `[0, 255]`.
/// - `P010` (`R16Unorm` / `Rg16Unorm`): 10-bit values occupy the upper 10 bits of each 16-bit lane (`code << 6`),
///   so multiplying by `65535.0 / 64.0` recovers `[0, 1023]`.
#[must_use]
pub(crate) const fn sample_scale_for_semi_planar(format: SemiPlanarFormat) -> f32 {
    match format {
        SemiPlanarFormat::Nv12 => 255.0,
        SemiPlanarFormat::P010 => 65535.0 / 64.0,
    }
}

/// Inclusive chroma texel bounds `[min_cx, min_cy, max_cx, max_cy]` for a non-empty visible `crop`.
///
/// Clamping chroma interpolation to these bounds prevents coded alignment padding outside `crop`
/// (such as rows `1080..1088` on 1080p surfaces) and cropped-out top/left margins from bleeding into the picture.
#[must_use]
pub(crate) fn chroma_bounds(crop: CropRect, chroma_shift: (u32, u32)) -> [f32; 4] {
    let min_x = crop.left >> chroma_shift.0;
    let min_y = crop.top >> chroma_shift.1;
    let max_x = (crop.left + (crop.width - 1)) >> chroma_shift.0;
    let max_y = (crop.top + (crop.height - 1)) >> chroma_shift.1;
    // Video dimensions are well within f32's exact 24-bit integer range (<= 16_777_216).
    #[allow(clippy::cast_precision_loss)]
    [min_x as f32, min_y as f32, max_x as f32, max_y as f32]
}

/// Packs the colour conversion, chroma siting, crop clamping, and tone-mapping uniforms for the convert pass.
#[must_use]
pub(crate) fn convert_uniforms(
    resolved: &Resolved,
    bits: u32,
    chroma_shift: (u32, u32),
    curve: Option<&Curve>,
    crop: CropRect,
    sample_scale: f32,
) -> [u8; CONVERT_SIZE] {
    let yuv = colour::yuv_to_rgb(resolved.matrix);
    let gamut = colour::gamut_to_bt709(resolved.primaries);
    let (scale, offset) = colour::normalise(resolved.full_range, bits);
    let transfer_id = match resolved.transfer {
        Transfer::Bt1886 => 0,
        Transfer::Srgb => 1,
        Transfer::Linear => 2,
        Transfer::Pq => 3,
        Transfer::Hlg => 4,
    };
    let compresses = u32::from_le_bytes(compresses_word(curve));
    let bounds = chroma_bounds(crop, chroma_shift);
    let blocks: [[u8; 16]; 14] = [
        mat3_col(yuv, 0),
        mat3_col(yuv, 1),
        mat3_col(yuv, 2),
        mat3_col(gamut, 0),
        mat3_col(gamut, 1),
        mat3_col(gamut, 2),
        vec4_f32([to_f32(scale[0]), to_f32(scale[1]), to_f32(scale[2]), 0.0]),
        vec4_f32([to_f32(offset[0]), to_f32(offset[1]), to_f32(offset[2]), 0.0]),
        tonemap_block(curve),
        vec4_f32([
            resolved.chroma.x,
            resolved.chroma.y,
            to_f32(SDR_PEAK_NITS),
            sample_scale,
        ]),
        vec4_u32([transfer_id, chroma_shift.0, chroma_shift.1, compresses]),
        vec4_f32(bounds),
        vec4_u32([crop.left, crop.top, 0, 0]),
        stats_block(false, false, crop.width),
    ];
    let mut out = [0_u8; CONVERT_SIZE];
    out.copy_from_slice(blocks.as_flattened());
    out
}

/// The convert pass `tonemap` vector for `curve`: `[ks, em, slope, pq_peak]`, or `[1.0; 4]` without a curve.
#[must_use]
pub(crate) fn tonemap_block(curve: Option<&Curve>) -> [u8; 16] {
    vec4_f32(match curve {
        Some(curve) => [
            to_f32(curve.ks()),
            to_f32(curve.em()),
            to_f32(curve.slope()),
            to_f32(curve.pq_peak()),
        ],
        None => [1.0; 4],
    })
}

/// The convert pass `flags.w` word for `curve`: `1` when it compresses, else `0`.
#[must_use]
pub(crate) fn compresses_word(curve: Option<&Curve>) -> [u8; 4] {
    u32::from(curve.is_some_and(Curve::compresses)).to_le_bytes()
}

/// The convert pass `stats` vector for a picture `width` pixels wide: `[count, sum, tiles_x, 0]`, where `count` is `1`
/// when the draw counts the PQ histogram and `sum` is `1` when it sums the ambient copy's partial sums.
#[must_use]
pub(crate) fn stats_block(count: bool, sum: bool, width: u32) -> [u8; 16] {
    vec4_u32([
        u32::from(count),
        u32::from(sum),
        width.div_ceil(CONVERT_TILE),
        0,
    ])
}

/// The scale pass `glow` vector for a clamped ambient `level` and a `target`-sized picture.
#[must_use]
pub(crate) fn glow_block(level: f32, target: (u32, u32)) -> [u8; 16] {
    vec4_u32([
        level.to_bits(),
        u32::from(ambient::glow_on(level)),
        target.0,
        target.1,
    ])
}

/// Packs the ambient sum pass uniforms for a converted picture of `size`.
#[must_use]
pub(crate) fn ambient_sum_uniforms(size: (u32, u32)) -> [u8; AMBIENT_SUM_SIZE] {
    vec4_u32([
        size.0,
        size.1,
        size.0.div_ceil(CONVERT_TILE),
        u32::from(!ambient::sums_in_convert(size)),
    ])
}

/// `bytes` (packed by [`convert_uniforms`]) with the tone fields rewritten for `curve`.
#[must_use]
pub(crate) fn with_tone(
    mut bytes: [u8; CONVERT_SIZE],
    curve: Option<&Curve>,
) -> [u8; CONVERT_SIZE] {
    bytes[TONEMAP_OFFSET..TONEMAP_OFFSET + 16].copy_from_slice(&tonemap_block(curve));
    bytes[COMPRESSES_OFFSET..COMPRESSES_OFFSET + 4].copy_from_slice(&compresses_word(curve));
    bytes
}

/// Packs the source dimensions, destination rectangle, and filter mode for the scale pass.
#[must_use]
pub(crate) fn scale_uniforms(
    src_size: (u32, u32),
    rect: Rect,
    mode: ScaleMode,
) -> [u8; SCALE_SIZE] {
    let blocks: [[u8; 16]; 3] = [
        vec4_u32([src_size.0, src_size.1, rect.x, rect.y]),
        vec4_u32([rect.width, rect.height, mode as u32, 0]),
        [0; 16],
    ];
    let mut out = [0_u8; SCALE_SIZE];
    out.copy_from_slice(blocks.as_flattened());
    out
}

/// Packs the output encoding selector and dither step for the output pass.
#[must_use]
pub(crate) fn output_uniforms(encoding: OutputEncoding) -> [u8; OUTPUT_SIZE] {
    let dither_scale: f32 = match encoding {
        OutputEncoding::Srgb8 => 1.0 / 255.0,
    };
    let words = [
        (encoding as u32).to_le_bytes(),
        dither_scale.to_le_bytes(),
        0_u32.to_le_bytes(),
        0_u32.to_le_bytes(),
    ];
    let mut out = [0_u8; OUTPUT_SIZE];
    out.copy_from_slice(words.as_flattened());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use koma_core::{
        ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries, ColourRange,
        ColourTransfer, PixelFormat,
    };

    use crate::colour::{self, Matrix, Primaries, Siting, Transfer};
    use crate::tonemap::SDR_PEAK_NITS;

    fn read_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn read_f32(bytes: &[u8], offset: usize) -> f32 {
        f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn read_vec4_u32(bytes: &[u8], offset: usize) -> [u32; 4] {
        [
            read_u32(bytes, offset),
            read_u32(bytes, offset + 4),
            read_u32(bytes, offset + 8),
            read_u32(bytes, offset + 12),
        ]
    }

    fn assert_packed_f32(actual: f32, expected: f64, what: &str) {
        let tolerance = expected.abs().max(1.0) * f64::from(f32::EPSILON);
        assert!(
            (f64::from(actual) - expected).abs() <= tolerance,
            "{what}: {actual} does not match {expected} within {tolerance}"
        );
    }

    fn assert_mat3_col_major(bytes: &[u8], offset: usize, expected: [[f64; 3]; 3], what: &str) {
        for col in 0..3 {
            let base = offset + col * 16;
            for (row, expected_row) in expected.iter().enumerate() {
                assert_packed_f32(
                    read_f32(bytes, base + row * 4),
                    expected_row[col],
                    &format!("{what}[{row}][{col}]"),
                );
            }
            assert_eq!(
                read_u32(bytes, base + 12),
                0,
                "{what} column {col} padding must be zero"
            );
        }
    }

    fn check_layout(block_name: &str, total_size: usize, fields: &[(&str, usize, usize, usize)]) {
        assert_eq!(
            total_size % 16,
            0,
            "{block_name} uniform size {total_size} must be a multiple of 16"
        );
        let mut cursor = 0_usize;
        for &(name, offset, size, align) in fields {
            assert!(size > 0, "{block_name}.{name} must have positive size");
            assert_eq!(
                offset % align,
                0,
                "{block_name}.{name} offset {offset} is not aligned to {align}"
            );
            assert!(
                offset >= cursor,
                "{block_name}.{name} at {offset} overlaps previous field ending at {cursor}"
            );
            assert_eq!(
                offset, cursor,
                "{block_name}.{name} leaves an undocumented gap after {cursor}"
            );
            cursor = offset + size;
        }
        assert_eq!(
            cursor, total_size,
            "{block_name} fields end at {cursor}, expected {total_size}"
        );
    }

    #[test]
    fn uniform_sizes_are_multiples_of_sixteen_and_fields_do_not_overlap() {
        // Each entry is (name, offset, size, wgsl_uniform_alignment).
        check_layout(
            "convert",
            CONVERT_SIZE,
            &[
                ("yuv_to_rgb", 0, 48, 16),
                ("gamut", 48, 48, 16),
                ("norm_scale", 96, 16, 16),
                ("norm_offset", 112, 16, 16),
                ("tonemap", 128, 16, 16),
                ("chroma_and_sdr", 144, 16, 16),
                ("flags", 160, 16, 16),
                ("chroma_bounds", 176, 16, 16),
                ("crop_origin", 192, 16, 16),
                ("stats", STATS_OFFSET, 16, 16),
            ],
        );
        check_layout(
            "scale",
            SCALE_SIZE,
            &[
                ("src_and_origin", 0, 16, 16),
                ("size_and_mode", 16, 16, 16),
                ("glow", GLOW_OFFSET, 16, 16),
            ],
        );
        check_layout(
            "ambient sum",
            AMBIENT_SUM_SIZE,
            &[("size_tiles_direct", 0, 16, 16)],
        );
        check_layout(
            "output",
            OUTPUT_SIZE,
            &[
                ("encoding_id", 0, 4, 4),
                ("dither_scale", 4, 4, 4),
                ("padding", 8, 8, 8),
            ],
        );
    }

    #[test]
    fn convert_uniforms_round_trips_bt2020_pq_stream() {
        let description = ColourDescription {
            matrix: ColourMatrix::Bt2020Ncl,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt2020,
            transfer: ColourTransfer::Pq,
            chroma: ChromaLocation::TopLeft,
        };
        let resolved = colour::resolve(&description, PixelFormat::Yuv420p10, 3840, 2160);
        let curve = Curve::new(1000.0);
        let bytes = convert_uniforms(
            &resolved,
            10,
            (1, 1),
            Some(&curve),
            CropRect::full(3840, 2160),
            1.0,
        );

        let expected_yuv = colour::yuv_to_rgb(Matrix::Bt2020);
        assert_mat3_col_major(&bytes, 0, expected_yuv, "yuv_to_rgb");
        // Spot-check off-diagonal asymmetry to ensure column-major, not row-major, packing.
        assert_packed_f32(read_f32(&bytes, 4), expected_yuv[1][0], "yuv_to_rgb[1][0]");
        assert_packed_f32(read_f32(&bytes, 32), expected_yuv[0][2], "yuv_to_rgb[0][2]");

        let expected_gamut = colour::gamut_to_bt709(Primaries::Bt2020);
        assert_mat3_col_major(&bytes, 48, expected_gamut, "gamut");
        assert_packed_f32(read_f32(&bytes, 52), expected_gamut[1][0], "gamut[1][0]");
        assert_packed_f32(read_f32(&bytes, 64), expected_gamut[0][1], "gamut[0][1]");

        let (expected_scale, expected_offset) = colour::normalise(false, 10);
        for channel in 0..3 {
            assert_packed_f32(
                read_f32(&bytes, 96 + channel * 4),
                expected_scale[channel],
                &format!("norm_scale[{channel}]"),
            );
            assert_packed_f32(
                read_f32(&bytes, 112 + channel * 4),
                expected_offset[channel],
                &format!("norm_offset[{channel}]"),
            );
        }
        assert_eq!(read_u32(&bytes, 108), 0, "norm_scale padding must be zero");
        assert_eq!(read_u32(&bytes, 124), 0, "norm_offset padding must be zero");

        assert_packed_f32(read_f32(&bytes, 128), curve.ks(), "tonemap.ks");
        assert_packed_f32(read_f32(&bytes, 132), curve.em(), "tonemap.em");
        assert_packed_f32(read_f32(&bytes, 136), curve.slope(), "tonemap.slope");
        assert_packed_f32(read_f32(&bytes, 140), curve.pq_peak(), "tonemap.pq_peak");

        assert_eq!(read_f32(&bytes, 144).to_bits(), (-0.5_f32).to_bits());
        assert_eq!(read_f32(&bytes, 148).to_bits(), (-0.5_f32).to_bits());
        assert_packed_f32(read_f32(&bytes, 152), SDR_PEAK_NITS, "sdr_peak_nits");
        assert_eq!(
            read_f32(&bytes, 156).to_bits(),
            1.0_f32.to_bits(),
            "planar sample_scale must be 1.0"
        );

        assert_eq!(read_vec4_u32(&bytes, 160), [3, 1, 1, 1]);
        assert_eq!(read_f32(&bytes, 176).to_bits(), 0.0_f32.to_bits());
        assert_eq!(read_f32(&bytes, 180).to_bits(), 0.0_f32.to_bits());
        assert_eq!(read_f32(&bytes, 184).to_bits(), 1919.0_f32.to_bits());
        assert_eq!(read_f32(&bytes, 188).to_bits(), 1079.0_f32.to_bits());
        assert_eq!(read_vec4_u32(&bytes, 192), [0, 0, 0, 0]);
    }

    #[test]
    fn convert_uniforms_packs_every_transfer_id_chroma_siting_and_range() {
        let transfers = [
            (Transfer::Bt1886, 0_u32),
            (Transfer::Srgb, 1),
            (Transfer::Linear, 2),
            (Transfer::Pq, 3),
            (Transfer::Hlg, 4),
        ];
        for (transfer, expected_id) in transfers {
            let resolved = Resolved {
                matrix: Matrix::Bt709,
                full_range: true,
                primaries: Primaries::Bt709,
                transfer,
                chroma: Siting { x: -0.5, y: 0.25 },
            };
            let bytes = convert_uniforms(&resolved, 8, (1, 0), None, CropRect::full(16, 16), 1.0);
            assert_eq!(read_vec4_u32(&bytes, 160), [expected_id, 1, 0, 0]);
            assert_eq!(read_f32(&bytes, 144).to_bits(), (-0.5_f32).to_bits());
            assert_eq!(read_f32(&bytes, 148).to_bits(), 0.25_f32.to_bits());
        }

        // Verify swapped chroma_shift and full-range 8-bit normalisation.
        let resolved = Resolved {
            matrix: Matrix::Bt601,
            full_range: true,
            primaries: Primaries::DisplayP3,
            transfer: Transfer::Srgb,
            chroma: Siting { x: 0.0, y: 0.5 },
        };
        let bytes = convert_uniforms(&resolved, 8, (0, 1), None, CropRect::full(16, 16), 1.0);
        let (expected_scale, expected_offset) = colour::normalise(true, 8);
        for channel in 0..3 {
            assert_packed_f32(
                read_f32(&bytes, 96 + channel * 4),
                expected_scale[channel],
                &format!("full-range scale[{channel}]"),
            );
            assert_packed_f32(
                read_f32(&bytes, 112 + channel * 4),
                expected_offset[channel],
                &format!("full-range offset[{channel}]"),
            );
        }
        assert_eq!(read_f32(&bytes, 144).to_bits(), 0.0_f32.to_bits());
        assert_eq!(read_f32(&bytes, 148).to_bits(), 0.5_f32.to_bits());
        assert_eq!(read_vec4_u32(&bytes, 160), [1, 0, 1, 0]);
    }

    #[test]
    fn convert_uniforms_packs_neutral_tonemap_when_absent_or_not_compressing() {
        let resolved = Resolved {
            matrix: Matrix::Bt709,
            full_range: false,
            primaries: Primaries::Bt709,
            transfer: Transfer::Bt1886,
            chroma: Siting { x: 0.0, y: 0.0 },
        };

        let absent = convert_uniforms(&resolved, 8, (0, 0), None, CropRect::full(16, 16), 1.0);
        for lane in 0..4 {
            assert_eq!(
                read_f32(&absent, 128 + lane * 4).to_bits(),
                1.0_f32.to_bits()
            );
        }
        assert_eq!(read_u32(&absent, 172), 0);

        let non_compressing = Curve::new(100.0);
        let flat = convert_uniforms(
            &resolved,
            8,
            (0, 0),
            Some(&non_compressing),
            CropRect::full(16, 16),
            1.0,
        );
        for lane in 0..4 {
            assert_eq!(read_f32(&flat, 128 + lane * 4).to_bits(), 1.0_f32.to_bits());
        }
        assert_eq!(read_u32(&flat, 172), 0);

        let compressing = Curve::new(4000.0);
        let hdr = convert_uniforms(
            &resolved,
            10,
            (1, 1),
            Some(&compressing),
            CropRect::full(16, 16),
            1.0,
        );
        assert_packed_f32(read_f32(&hdr, 128), compressing.ks(), "4000 nit ks");
        assert_packed_f32(read_f32(&hdr, 132), compressing.em(), "4000 nit em");
        assert_packed_f32(read_f32(&hdr, 136), compressing.slope(), "4000 nit slope");
        assert_packed_f32(
            read_f32(&hdr, 140),
            compressing.pq_peak(),
            "4000 nit pq_peak",
        );
        assert_eq!(read_u32(&hdr, 172), 1);
    }

    #[test]
    fn scale_uniforms_packs_source_rect_and_every_mode() {
        let rect = Rect {
            x: 120,
            y: 80,
            width: 1920,
            height: 1080,
        };
        let modes = [
            (ScaleMode::Bilinear, 0_u32),
            (ScaleMode::BicubicHorizontal, 1),
            (ScaleMode::BicubicVertical, 2),
        ];
        for (mode, expected_id) in modes {
            let bytes = scale_uniforms((3840, 2160), rect, mode);
            assert_eq!(read_vec4_u32(&bytes, 0), [3840, 2160, 120, 80]);
            assert_eq!(read_vec4_u32(&bytes, 16), [1920, 1080, expected_id, 0]);
            assert_eq!(read_vec4_u32(&bytes, GLOW_OFFSET), [0; 4]);
        }
    }

    #[test]
    fn glow_and_ambient_sum_blocks_pack_level_and_path() {
        let glow = glow_block(0.75, (2560, 1600));
        assert_eq!(read_f32(&glow, 0).to_bits(), 0.75_f32.to_bits());
        assert_eq!(read_vec4_u32(&glow, 0)[1..], [1, 2560, 1600]);
        assert_eq!(read_vec4_u32(&glow_block(0.0, (64, 32)), 0), [0, 0, 64, 32]);
        assert_eq!(
            read_vec4_u32(&ambient_sum_uniforms((3840, 2160)), 0),
            [3840, 2160, 60, 0]
        );
        assert_eq!(
            read_vec4_u32(&ambient_sum_uniforms((767, 384)), 0),
            [767, 384, 12, 1]
        );
    }

    #[test]
    fn output_uniforms_packs_srgb8_encoding_and_dither_scale() {
        let bytes = output_uniforms(OutputEncoding::Srgb8);
        assert_eq!(read_u32(&bytes, 0), 0);
        assert_eq!(
            read_f32(&bytes, 4).to_bits(),
            (1.0_f32 / 255.0_f32).to_bits()
        );
        assert_eq!(read_u32(&bytes, 8), 0);
        assert_eq!(read_u32(&bytes, 12), 0);
    }

    #[test]
    fn chroma_bounds_and_sample_scale_match_crop_and_semi_planar_formats() {
        use koma_core::hw::{CropRect, SemiPlanarFormat};

        assert_eq!(
            sample_scale_for_semi_planar(SemiPlanarFormat::Nv12).to_bits(),
            255.0_f32.to_bits()
        );
        assert_eq!(
            sample_scale_for_semi_planar(SemiPlanarFormat::P010).to_bits(),
            (65535.0_f32 / 64.0).to_bits()
        );

        // 1920x1080 crop inside 1920x1088 coded 4:2:0 clamps max_cy strictly to 539 (excluding rows 540..544).
        assert_eq!(
            chroma_bounds(CropRect::full(1920, 1080), (1, 1)).map(f32::to_bits),
            [0.0_f32, 0.0, 959.0, 539.0].map(f32::to_bits)
        );
        // Offset crop (16, 12, 320, 180) in 4:2:0 clamps chroma strictly to [8..=167] x [6..=95].
        assert_eq!(
            chroma_bounds(
                CropRect {
                    left: 16,
                    top: 12,
                    width: 320,
                    height: 180,
                },
                (1, 1),
            )
            .map(f32::to_bits),
            [8.0_f32, 6.0, 167.0, 95.0].map(f32::to_bits)
        );
        // Odd size and 4:2:2 / 4:4:4 / 1x1.
        assert_eq!(
            chroma_bounds(CropRect::full(1919, 1079), (1, 1)).map(f32::to_bits),
            [0.0_f32, 0.0, 959.0, 539.0].map(f32::to_bits)
        );
        assert_eq!(
            chroma_bounds(
                CropRect {
                    left: 4,
                    top: 3,
                    width: 10,
                    height: 7,
                },
                (1, 0),
            )
            .map(f32::to_bits),
            [2.0_f32, 3.0, 6.0, 9.0].map(f32::to_bits)
        );
        assert_eq!(
            chroma_bounds(
                CropRect {
                    left: 5,
                    top: 7,
                    width: 8,
                    height: 6,
                },
                (0, 0),
            )
            .map(f32::to_bits),
            [5.0_f32, 7.0, 12.0, 12.0].map(f32::to_bits)
        );
        assert_eq!(
            chroma_bounds(CropRect::full(1, 1), (1, 1)).map(f32::to_bits),
            [0.0_f32, 0.0, 0.0, 0.0].map(f32::to_bits)
        );

        let resolved = Resolved {
            matrix: Matrix::Bt709,
            full_range: false,
            primaries: Primaries::Bt709,
            transfer: Transfer::Bt1886,
            chroma: Siting { x: -0.5, y: 0.0 },
        };
        let crop = CropRect {
            left: 16,
            top: 12,
            width: 320,
            height: 180,
        };
        let bytes = convert_uniforms(
            &resolved,
            10,
            (1, 1),
            None,
            crop,
            sample_scale_for_semi_planar(SemiPlanarFormat::P010),
        );
        assert_eq!(
            read_f32(&bytes, 156).to_bits(),
            (65535.0_f32 / 64.0).to_bits()
        );
        assert_eq!(read_f32(&bytes, 176).to_bits(), 8.0_f32.to_bits());
        assert_eq!(read_f32(&bytes, 180).to_bits(), 6.0_f32.to_bits());
        assert_eq!(read_f32(&bytes, 184).to_bits(), 167.0_f32.to_bits());
        assert_eq!(read_f32(&bytes, 188).to_bits(), 95.0_f32.to_bits());
        assert_eq!(read_vec4_u32(&bytes, 192), [16, 12, 0, 0]);
    }

    #[test]
    fn with_tone_rewrites_only_the_tone_fields() {
        let description = ColourDescription {
            matrix: ColourMatrix::Bt2020Ncl,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt2020,
            transfer: ColourTransfer::Pq,
            chroma: ChromaLocation::TopLeft,
        };
        let resolved = colour::resolve(&description, PixelFormat::Yuv420p10, 64, 8);
        let pack = |curve: Option<&Curve>| {
            convert_uniforms(&resolved, 10, (1, 1), curve, CropRect::full(64, 8), 1.0)
        };
        let (low, high) = (Curve::new(1000.0), Curve::new(4000.0));
        let packed = pack(Some(&low));
        assert_eq!(with_tone(packed, Some(&high)), pack(Some(&high)));
        assert_eq!(with_tone(packed, None), pack(None));
        assert_eq!(
            packed[TONEMAP_OFFSET..TONEMAP_OFFSET + 16],
            tonemap_block(Some(&low))
        );
        assert_eq!(
            packed[COMPRESSES_OFFSET..COMPRESSES_OFFSET + 4],
            compresses_word(Some(&low))
        );
        assert_eq!(compresses_word(None), [0; 4]);
    }

    #[test]
    fn stats_block_counts_and_tiles() {
        assert_eq!(
            read_vec4_u32(&stats_block(true, false, 3840), 0),
            [1, 0, 60, 0]
        );
        assert_eq!(
            read_vec4_u32(&stats_block(false, true, 65), 0),
            [0, 1, 2, 0]
        );
        assert_eq!(
            read_vec4_u32(&stats_block(false, false, 64), 0),
            [0, 0, 1, 0]
        );
        let description = ColourDescription {
            matrix: ColourMatrix::Bt709,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt709,
            transfer: ColourTransfer::Bt709,
            chroma: ChromaLocation::Left,
        };
        let resolved = colour::resolve(&description, PixelFormat::Yuv420p, 200, 8);
        let crop = CropRect {
            left: 2,
            top: 0,
            width: 130,
            height: 8,
        };
        let packed = convert_uniforms(&resolved, 8, (1, 1), None, crop, 1.0);
        assert_eq!(read_vec4_u32(&packed, STATS_OFFSET), [0, 0, 3, 0]);
    }
}
