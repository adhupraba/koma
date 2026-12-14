//! What a frame's colour description means: the guesses for what the stream leaves unstated (step 5 design,
//! section 5.2), and the matrices and per-channel scales the shaders apply. Pure functions in `f64`; they are also the
//! reference the GPU output is tested against (ADR-0045).

use koma_core::{
    ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries, ColourRange, ColourTransfer,
    PixelFormat,
};

/// A colour description with every part decided: what the renderer applies to a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    /// The `Y'CbCr` to `R'G'B'` matrix.
    pub matrix: Matrix,
    /// Whether samples use the full range; otherwise the limited (studio) range.
    pub full_range: bool,
    /// The primaries of the decoded RGB.
    pub primaries: Primaries,
    /// The transfer curve of the decoded RGB.
    pub transfer: Transfer,
    /// Where the chroma samples sit.
    pub chroma: Siting,
}

/// The `Y'CbCr` to `R'G'B'` matrices Koma applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    /// ITU-R BT.601: `Kr` 0.299, `Kb` 0.114.
    Bt601,
    /// ITU-R BT.709: `Kr` 0.2126, `Kb` 0.0722.
    Bt709,
    /// ITU-R BT.2020, non-constant luminance: `Kr` 0.2627, `Kb` 0.0593.
    Bt2020,
}

/// The primaries Koma converts from (ITU-T H.273, table 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primaries {
    /// BT.601 625-line (EBU), D65.
    Bt601Pal,
    /// BT.601 525-line (SMPTE 170M), D65.
    Bt601Ntsc,
    /// BT.709, D65.
    Bt709,
    /// BT.2020, D65.
    Bt2020,
    /// DCI-P3 (SMPTE RP 431-2), with the DCI white (0.314, 0.351).
    DciP3,
    /// Display P3 (SMPTE EG 432-1): the DCI-P3 primaries with D65.
    DisplayP3,
}

/// The transfer curves Koma applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    /// ITU-R BT.1886: display gamma 2.4.
    Bt1886,
    /// sRGB (IEC 61966-2-1).
    Srgb,
    /// Linear light.
    Linear,
    /// SMPTE ST 2084 (PQ).
    Pq,
    /// Hybrid log-gamma (ITU-R BT.2100).
    Hlg,
}

/// Where the chroma samples sit: their offset, in luma samples, from the centre of the luma samples each one covers.
/// `(0, 0)` is centred; `(-0.5, 0)` is co-sited with the left luma column (MPEG-2 and H.264 4:2:0). A direction in
/// which the format does not subsample chroma is always 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Siting {
    /// The horizontal offset; negative is to the left.
    pub x: f32,
    /// The vertical offset; negative is up.
    pub y: f32,
}

/// Decides every part of `colour` for a picture of `format` that is `width` by `height` samples.
///
/// What the stream leaves unstated is guessed by the common conventions (step 5 design, section 5.2). A picture at
/// least 1280 samples wide or more than 576 rows high is high definition. The matrix is BT.2020 with BT.2020
/// primaries, else BT.709 in high definition and BT.601 below it; the primaries are BT.709 in high definition, else
/// BT.601 PAL at 576 rows, BT.601 NTSC at 480 or 486 rows, and BT.709 otherwise; the transfer is BT.1886; the range is
/// limited; and the chroma sits left in 4:2:0 and 4:2:2. Matrices Koma does not apply (`Identity`, `ICtCp`, `Other`)
/// get the same guess as an unstated one, BT.2020 constant luminance gets the non-constant matrix, and `Other`
/// primaries and transfers get the unstated guess. Nothing is logged here; a caller that wants to report a guess
/// compares the result with `colour`.
#[must_use]
pub fn resolve(
    colour: &ColourDescription,
    format: PixelFormat,
    width: u32,
    height: u32,
) -> Resolved {
    let high_definition = width >= 1280 || height > 576;
    Resolved {
        matrix: matrix(*colour, high_definition),
        full_range: colour.range == ColourRange::Full,
        primaries: primaries(colour.primaries, high_definition, height),
        transfer: transfer(colour.transfer),
        chroma: siting(colour.chroma, format),
    }
}

fn matrix(colour: ColourDescription, high_definition: bool) -> Matrix {
    match colour.matrix {
        ColourMatrix::Bt601 => Matrix::Bt601,
        ColourMatrix::Bt709 => Matrix::Bt709,
        ColourMatrix::Bt2020Ncl | ColourMatrix::Bt2020Cl => Matrix::Bt2020,
        // Unspecified, and the matrices Koma does not apply: the guess.
        _ if colour.primaries == ColourPrimaries::Bt2020 => Matrix::Bt2020,
        _ if high_definition => Matrix::Bt709,
        _ => Matrix::Bt601,
    }
}

fn primaries(stated: ColourPrimaries, high_definition: bool, height: u32) -> Primaries {
    match stated {
        ColourPrimaries::Bt601Pal => Primaries::Bt601Pal,
        ColourPrimaries::Bt601Ntsc => Primaries::Bt601Ntsc,
        ColourPrimaries::Bt709 => Primaries::Bt709,
        ColourPrimaries::Bt2020 => Primaries::Bt2020,
        ColourPrimaries::DciP3 => Primaries::DciP3,
        ColourPrimaries::DisplayP3 => Primaries::DisplayP3,
        // Unspecified and other primaries: the guess.
        _ if high_definition => Primaries::Bt709,
        _ if height == 576 => Primaries::Bt601Pal,
        _ if height == 480 || height == 486 => Primaries::Bt601Ntsc,
        _ => Primaries::Bt709,
    }
}

fn transfer(stated: ColourTransfer) -> Transfer {
    match stated {
        ColourTransfer::Srgb => Transfer::Srgb,
        ColourTransfer::Linear => Transfer::Linear,
        ColourTransfer::Pq => Transfer::Pq,
        ColourTransfer::Hlg => Transfer::Hlg,
        // BT.709 content is shown with the BT.1886 display curve; unspecified and other curves are guessed so.
        _ => Transfer::Bt1886,
    }
}

fn siting(location: ChromaLocation, format: PixelFormat) -> Siting {
    let (horizontal, vertical) = match format {
        PixelFormat::Yuv420p | PixelFormat::Yuv420p10 | PixelFormat::Yuv420p12 => (true, true),
        PixelFormat::Yuv422p | PixelFormat::Yuv422p10 | PixelFormat::Yuv422p12 => (true, false),
        // 4:4:4, and formats Koma does not show: no subsampling.
        _ => (false, false),
    };
    let (x, y) = match location {
        ChromaLocation::Centre => (0.0, 0.0),
        ChromaLocation::TopLeft => (-0.5, -0.5),
        ChromaLocation::Top => (0.0, -0.5),
        ChromaLocation::BottomLeft => (-0.5, 0.5),
        ChromaLocation::Bottom => (0.0, 0.5),
        // Left, and unspecified: the MPEG-2 and H.264 default.
        _ => (-0.5, 0.0),
    };
    Siting {
        x: if horizontal { x } else { 0.0 },
        y: if vertical { y } else { 0.0 },
    }
}

/// A 3 × 3 matrix, row by row.
type Grid = [[f64; 3]; 3];

/// `Y'CbCr` to `R'G'B'` for BT.601 (`Kr` 0.299, `Kb` 0.114).
const BT601_TO_RGB: Grid = [
    [1.0, 0.0, 1.402],
    [1.0, -0.344_136_286_201_022_16, -0.714_136_286_201_022_1],
    [1.0, 1.772, 0.0],
];

/// `Y'CbCr` to `R'G'B'` for BT.709 (`Kr` 0.2126, `Kb` 0.0722).
const BT709_TO_RGB: Grid = [
    [1.0, 0.0, 1.5748],
    [1.0, -0.187_324_272_930_648_8, -0.468_124_272_930_648_84],
    [1.0, 1.8556, 0.0],
];

/// `Y'CbCr` to `R'G'B'` for BT.2020 (`Kr` 0.2627, `Kb` 0.0593).
const BT2020_TO_RGB: Grid = [
    [1.0, 0.0, 1.4746],
    [1.0, -0.164_553_126_843_657_78, -0.571_353_126_843_657_8],
    [1.0, 1.8814, 0.0],
];

/// The matrix that turns Y' and centred Cb, Cr (columns, in that order) into R'G'B' (rows). The values are worked out
/// from the matrix's `Kr` and `Kb` (`Kg = 1 − Kr − Kb`); the tests work them out again and compare.
#[must_use]
pub fn yuv_to_rgb(matrix: Matrix) -> [[f64; 3]; 3] {
    match matrix {
        Matrix::Bt601 => BT601_TO_RGB,
        Matrix::Bt709 => BT709_TO_RGB,
        Matrix::Bt2020 => BT2020_TO_RGB,
    }
}

/// The offsets of limited range at every depth: luma starts at 16/219 of its span, chroma is centred at 128/224 of its.
const LIMITED_OFFSET: [f64; 3] = [-16.0 / 219.0, -128.0 / 224.0, -128.0 / 224.0];

/// The scale and offset, per channel (Y', Cb, Cr), that turn a `bits`-deep code value into Y' in 0 to 1 and Cb, Cr
/// centred on 0: `value = code * scale + offset`.
///
/// Limited range puts luma from `16·2^(bits−8)` to `235·2^(bits−8)` and chroma centred at `128·2^(bits−8)` over
/// `224·2^(bits−8)`; full range puts luma over `2^bits − 1` and chroma centred at `2^(bits−1)` over the same span.
///
/// Precondition: `bits` is 8, 10 or 12, the depths of the formats Koma shows.
#[must_use]
pub fn normalise(full_range: bool, bits: u32) -> ([f64; 3], [f64; 3]) {
    let depth = f64::from(bits);
    if full_range {
        let span = depth.exp2() - 1.0;
        let centre = -(depth - 1.0).exp2() / span;
        ([1.0 / span; 3], [0.0, centre, centre])
    } else {
        let unit = (depth - 8.0).exp2();
        let chroma = 1.0 / (224.0 * unit);
        ([1.0 / (219.0 * unit), chroma, chroma], LIMITED_OFFSET)
    }
}

/// BT.601 625-line (EBU) to BT.709.
const BT601_PAL_TO_BT709: Grid = [
    [1.044_043_208_762_834_6, -0.044_043_208_762_835_06, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.011_793_378_284_005_201, 0.988_206_621_715_995],
];

/// BT.601 525-line (SMPTE 170M) to BT.709.
const BT601_NTSC_TO_BT709: Grid = [
    [
        0.939_542_063_773_239_7,
        0.050_181_356_859_867_764,
        0.010_276_579_366_892_802,
    ],
    [
        0.017_772_223_143_560_854,
        0.965_792_862_496_904_7,
        0.016_434_914_359_534_654,
    ],
    [
        -0.001_621_599_943_185_538,
        -0.004_369_749_659_735_647,
        1.005_991_349_602_921_1,
    ],
];

/// BT.2020 to BT.709.
const BT2020_TO_BT709: Grid = [
    [
        1.660_491_002_108_434_7,
        -0.587_641_138_788_549_5,
        -0.072_849_863_319_884_86,
    ],
    [
        -0.124_550_474_521_590_52,
        1.132_899_897_125_959_8,
        -0.008_349_422_604_369_487,
    ],
    [
        -0.018_150_763_354_905_22,
        -0.100_578_898_008_007_36,
        1.118_729_661_362_912_5,
    ],
];

/// DCI-P3, its white adapted to D65, to BT.709.
const DCI_P3_TO_BT709: Grid = [
    [
        1.157_516_406_199_759_2,
        -0.154_962_378_073_857_96,
        -0.002_554_028_125_901_22,
    ],
    [
        -0.041_500_071_530_685_89,
        1.045_567_923_079_699,
        -0.004_067_851_549_013_256,
    ],
    [
        -0.018_050_038_956_253_976,
        -0.078_578_272_653_028_94,
        1.096_628_311_609_283_2,
    ],
];

/// Display P3 to BT.709.
const DISPLAY_P3_TO_BT709: Grid = [
    [1.224_940_176_280_559_6, -0.224_940_176_280_559_84, 0.0],
    [-0.042_056_954_709_688_066, 1.042_056_954_709_688, 0.0],
    [
        -0.019_637_554_590_334_436,
        -0.078_636_045_550_631_79,
        1.098_273_600_140_966_3,
    ],
];

/// The matrix that turns linear RGB in `from` primaries into linear RGB in BT.709 primaries.
///
/// The values are worked out once from the chromaticities of ITU-T H.273 (table 2) as SMPTE RP 177 forms RGB to
/// XYZ matrices; the tests work them out again and compare. DCI-P3's white (0.314, 0.351) is first adapted to D65
/// (0.3127, 0.3290) with the Bradford transform, whose cone response matrix is from Bruce Lindbloom, "Chromatic
/// Adaptation" (<http://www.brucelindbloom.com/Eqn_ChromAdapt.html>), as `CAT_BRADFORD` in colour-science's
/// `colour/adaptation/datasets/cat.py` cites and lists it (checked 2026-12-13). Every row sums to 1: white stays white.
#[must_use]
pub fn gamut_to_bt709(from: Primaries) -> [[f64; 3]; 3] {
    match from {
        Primaries::Bt709 => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        Primaries::Bt601Pal => BT601_PAL_TO_BT709,
        Primaries::Bt601Ntsc => BT601_NTSC_TO_BT709,
        Primaries::Bt2020 => BT2020_TO_BT709,
        Primaries::DciP3 => DCI_P3_TO_BT709,
        Primaries::DisplayP3 => DISPLAY_P3_TO_BT709,
    }
}

/// BT.709 luminance weights (`Kr`, `Kg`, `Kb`; sum = 1.0).
const BT709_LUMINANCE: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// Soft-clips linear BT.709 `rgb` into `[0, 1]` by desaturating out-of-gamut channels toward the pixel's BT.709
/// luminance, preserving luminance: negative channels are lifted toward luminance until they reach 0, and channels
/// above 1 are pulled toward luminance until they reach 1.
#[must_use]
pub fn soft_clip(rgb: [f64; 3]) -> [f64; 3] {
    let luma =
        BT709_LUMINANCE[0] * rgb[0] + BT709_LUMINANCE[1] * rgb[1] + BT709_LUMINANCE[2] * rgb[2];
    if luma <= 0.0 {
        return [0.0; 3];
    }
    if luma >= 1.0 {
        return [1.0; 3];
    }
    let lo = rgb[0].min(rgb[1]).min(rgb[2]);
    let hi = rgb[0].max(rgb[1]).max(rgb[2]);
    let low_scale = luma / (luma - lo).max(luma);
    let high_scale = (1.0 - luma) / (hi - luma).max(1.0 - luma);
    let scale = low_scale.min(high_scale);
    rgb.map(|c| (luma + scale * (c - luma)).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    use koma_core::{
        ChromaLocation as L, ColourMatrix as M, ColourPrimaries as P, ColourRange as R,
        ColourTransfer as T,
    };

    /// Every primaries Koma converts from.
    const ALL_PRIMARIES: [Primaries; 6] = [
        Primaries::Bt601Pal,
        Primaries::Bt601Ntsc,
        Primaries::Bt709,
        Primaries::Bt2020,
        Primaries::DciP3,
        Primaries::DisplayP3,
    ];

    fn described(matrix: M, primaries: P) -> ColourDescription {
        ColourDescription {
            matrix,
            primaries,
            ..ColourDescription::default()
        }
    }

    fn matrix_for(matrix: M, primaries: P, (width, height): (u32, u32)) -> Matrix {
        let colour = described(matrix, primaries);
        resolve(&colour, PixelFormat::Yuv420p, width, height).matrix
    }

    fn primaries_for(primaries: P, (width, height): (u32, u32)) -> Primaries {
        let colour = described(M::Unspecified, primaries);
        resolve(&colour, PixelFormat::Yuv420p, width, height).primaries
    }

    fn transfer_for(transfer: T) -> Transfer {
        let colour = ColourDescription {
            transfer,
            ..ColourDescription::default()
        };
        resolve(&colour, PixelFormat::Yuv420p, 1920, 1080).transfer
    }

    fn siting_for(chroma: L, format: PixelFormat) -> Siting {
        let colour = ColourDescription {
            chroma,
            ..ColourDescription::default()
        };
        resolve(&colour, format, 1920, 1080).chroma
    }

    fn assert_close(actual: Grid, expected: Grid, tolerance: f64) {
        for (row, (a, e)) in actual.iter().zip(expected).enumerate() {
            for (column, (a, e)) in a.iter().zip(e).enumerate() {
                assert!(
                    (a - e).abs() <= tolerance,
                    "[{row}][{column}]: {a} is not {e} within {tolerance}"
                );
            }
        }
    }

    /// `sample` mapped by `normalise`'s scale and offset for `channel` (0 luma, 1 and 2 chroma).
    fn normalised(full_range: bool, bits: u32, channel: usize, sample: f64) -> f64 {
        let (scale, offset) = normalise(full_range, bits);
        sample * scale[channel] + offset[channel]
    }

    fn assert_maps(full_range: bool, bits: u32, channel: usize, sample: f64, expected: f64) {
        let value = normalised(full_range, bits, channel, sample);
        assert!(
            (value - expected).abs() < 1e-12,
            "{bits}-bit channel {channel}: {sample} gives {value}, not {expected}"
        );
    }

    #[test]
    fn unstated_matrix_follows_the_frame_size() {
        let cases = [
            ((1280, 536), Matrix::Bt709),
            ((1440, 576), Matrix::Bt709),
            ((960, 720), Matrix::Bt709),
            ((3840, 2160), Matrix::Bt709),
            ((720, 576), Matrix::Bt601),
            ((720, 480), Matrix::Bt601),
            ((640, 360), Matrix::Bt601),
        ];
        for (size, expected) in cases {
            assert_eq!(
                matrix_for(M::Unspecified, P::Unspecified, size),
                expected,
                "{size:?}"
            );
        }
    }

    #[test]
    fn unstated_matrix_follows_bt2020_primaries() {
        assert_eq!(
            matrix_for(M::Unspecified, P::Bt2020, (720, 576)),
            Matrix::Bt2020
        );
        assert_eq!(
            matrix_for(M::Unspecified, P::Bt2020, (3840, 2160)),
            Matrix::Bt2020
        );
    }

    #[test]
    fn stated_matrices_are_kept_whatever_the_size() {
        assert_eq!(
            matrix_for(M::Bt601, P::Unspecified, (1920, 1080)),
            Matrix::Bt601
        );
        assert_eq!(
            matrix_for(M::Bt709, P::Unspecified, (720, 576)),
            Matrix::Bt709
        );
        assert_eq!(
            matrix_for(M::Bt2020Ncl, P::Unspecified, (720, 576)),
            Matrix::Bt2020
        );
        assert_eq!(
            matrix_for(M::Bt2020Cl, P::Unspecified, (720, 576)),
            Matrix::Bt2020
        );
    }

    #[test]
    fn matrices_koma_does_not_apply_get_the_guess_for_the_size() {
        for matrix in [M::ICtCp, M::Identity, M::Other] {
            let sd = matrix_for(matrix, P::Unspecified, (720, 576));
            assert_eq!(sd, Matrix::Bt601, "{matrix:?}");
            let hd = matrix_for(matrix, P::Unspecified, (1920, 1080));
            assert_eq!(hd, Matrix::Bt709, "{matrix:?}");
            let bt2020 = matrix_for(matrix, P::Bt2020, (1920, 1080));
            assert_eq!(bt2020, Matrix::Bt2020, "{matrix:?}");
        }
    }

    #[test]
    fn unstated_primaries_follow_the_frame_size() {
        let cases = [
            ((1280, 536), Primaries::Bt709),
            ((1440, 576), Primaries::Bt709),
            ((960, 720), Primaries::Bt709),
            ((1920, 1080), Primaries::Bt709),
            ((720, 576), Primaries::Bt601Pal),
            ((720, 486), Primaries::Bt601Ntsc),
            ((720, 480), Primaries::Bt601Ntsc),
            ((640, 360), Primaries::Bt709),
        ];
        for (size, expected) in cases {
            assert_eq!(primaries_for(P::Unspecified, size), expected, "{size:?}");
        }
        assert_eq!(primaries_for(P::Other, (720, 576)), Primaries::Bt601Pal);
    }

    #[test]
    fn stated_primaries_are_kept_whatever_the_size() {
        let (sd, hd) = ((720, 576), (1920, 1080));
        assert_eq!(primaries_for(P::Bt709, sd), Primaries::Bt709);
        assert_eq!(primaries_for(P::Bt601Pal, hd), Primaries::Bt601Pal);
        assert_eq!(primaries_for(P::Bt601Ntsc, hd), Primaries::Bt601Ntsc);
        assert_eq!(primaries_for(P::Bt2020, hd), Primaries::Bt2020);
        assert_eq!(primaries_for(P::DciP3, hd), Primaries::DciP3);
        assert_eq!(primaries_for(P::DisplayP3, hd), Primaries::DisplayP3);
    }

    #[test]
    fn unstated_and_bt709_transfers_are_bt1886() {
        assert_eq!(transfer_for(T::Unspecified), Transfer::Bt1886);
        assert_eq!(transfer_for(T::Bt709), Transfer::Bt1886);
        assert_eq!(transfer_for(T::Other), Transfer::Bt1886);
    }

    #[test]
    fn stated_transfers_are_kept() {
        assert_eq!(transfer_for(T::Srgb), Transfer::Srgb);
        assert_eq!(transfer_for(T::Linear), Transfer::Linear);
        assert_eq!(transfer_for(T::Pq), Transfer::Pq);
        assert_eq!(transfer_for(T::Hlg), Transfer::Hlg);
    }

    #[test]
    fn only_a_stated_full_range_is_full() {
        for (range, full) in [
            (R::Unspecified, false),
            (R::Limited, false),
            (R::Full, true),
        ] {
            let colour = ColourDescription {
                range,
                ..ColourDescription::default()
            };
            let resolved = resolve(&colour, PixelFormat::Yuv420p, 1920, 1080);
            assert_eq!(resolved.full_range, full, "{range:?}");
        }
    }

    #[test]
    fn left_and_unstated_siting_is_left_for_subsampled_chroma() {
        let left = Siting { x: -0.5, y: 0.0 };
        for format in [
            PixelFormat::Yuv420p,
            PixelFormat::Yuv422p,
            PixelFormat::Yuv422p10,
            PixelFormat::Yuv420p12,
        ] {
            assert_eq!(siting_for(L::Left, format), left, "{format:?}");
            assert_eq!(siting_for(L::Unspecified, format), left, "{format:?}");
        }
    }

    #[test]
    fn siting_follows_the_stated_location_in_4_2_0() {
        let cases = [
            (L::Centre, 0.0, 0.0),
            (L::TopLeft, -0.5, -0.5),
            (L::Top, 0.0, -0.5),
            (L::BottomLeft, -0.5, 0.5),
            (L::Bottom, 0.0, 0.5),
        ];
        for format in [PixelFormat::Yuv420p, PixelFormat::Yuv420p10] {
            for (location, x, y) in cases {
                assert_eq!(
                    siting_for(location, format),
                    Siting { x, y },
                    "{location:?}"
                );
            }
        }
    }

    #[test]
    fn siting_is_zero_in_directions_not_subsampled() {
        for format in [PixelFormat::Yuv422p, PixelFormat::Yuv422p12] {
            let top_left = siting_for(L::TopLeft, format);
            assert_eq!(top_left, Siting { x: -0.5, y: 0.0 }, "{format:?}");
        }
        let centred = Siting { x: 0.0, y: 0.0 };
        for format in [
            PixelFormat::Yuv444p,
            PixelFormat::Yuv444p10,
            PixelFormat::Yuv444p12,
            PixelFormat::Other,
        ] {
            assert_eq!(siting_for(L::Unspecified, format), centred, "{format:?}");
            assert_eq!(siting_for(L::TopLeft, format), centred, "{format:?}");
        }
    }

    #[test]
    fn the_unlabelled_4k_sample_resolves_to_bt709() {
        let resolved = resolve(
            &ColourDescription::default(),
            PixelFormat::Yuv420p,
            3840,
            2160,
        );
        assert_eq!(
            resolved,
            Resolved {
                matrix: Matrix::Bt709,
                full_range: false,
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt1886,
                chroma: Siting { x: -0.5, y: 0.0 },
            }
        );
    }

    #[test]
    fn yuv_to_rgb_matches_the_published_matrices() {
        // ITU-R BT.601-7, BT.709-6 and BT.2020-2, inverted from their Kr and Kb (Y', centred Cb, centred Cr).
        let cases = [
            (Matrix::Bt601, [1.402, -0.344_136, -0.714_136, 1.772]),
            (Matrix::Bt709, [1.5748, -0.187_324, -0.468_124, 1.8556]),
            (Matrix::Bt2020, [1.4746, -0.164_553, -0.571_353, 1.8814]),
        ];
        for (matrix, [r_cr, g_cb, g_cr, b_cb]) in cases {
            let expected = [[1.0, 0.0, r_cr], [1.0, g_cb, g_cr], [1.0, b_cb, 0.0]];
            assert_close(yuv_to_rgb(matrix), expected, 1e-6);
        }
        let row = yuv_to_rgb(Matrix::Bt709)[0];
        for (actual, expected) in row.into_iter().zip([1.0, 0.0, 1.5748]) {
            assert!((actual - expected).abs() < 1e-12, "{row:?}");
        }
    }

    #[test]
    fn yuv_to_rgb_derives_from_kr_and_kb() {
        for (matrix, kr, kb) in [
            (Matrix::Bt601, 0.299, 0.114),
            (Matrix::Bt709, 0.2126, 0.0722),
            (Matrix::Bt2020, 0.2627, 0.0593),
        ] {
            let kg = 1.0 - kr - kb;
            let expected = [
                [1.0, 0.0, 2.0 * (1.0 - kr)],
                [
                    1.0,
                    -2.0 * kb * (1.0 - kb) / kg,
                    -2.0 * kr * (1.0 - kr) / kg,
                ],
                [1.0, 2.0 * (1.0 - kb), 0.0],
            ];
            assert_close(yuv_to_rgb(matrix), expected, 1e-12);
        }
    }

    #[test]
    fn limited_range_spans_the_studio_levels() {
        for (bits, unit) in [(8, 1.0), (10, 4.0), (12, 16.0)] {
            assert_maps(false, bits, 0, 16.0 * unit, 0.0);
            assert_maps(false, bits, 0, 235.0 * unit, 1.0);
            for chroma in [1, 2] {
                assert_maps(false, bits, chroma, 128.0 * unit, 0.0);
                assert_maps(false, bits, chroma, 240.0 * unit, 0.5);
                assert_maps(false, bits, chroma, 16.0 * unit, -0.5);
            }
        }
        assert_maps(false, 10, 0, 64.0, 0.0);
        assert_maps(false, 10, 0, 940.0, 1.0);
        assert_maps(false, 10, 1, 512.0, 0.0);
        assert_maps(false, 10, 2, 960.0, 0.5);
    }

    #[test]
    fn full_range_spans_every_code() {
        for (bits, max, centre) in [(8, 255.0, 128.0), (10, 1023.0, 512.0), (12, 4095.0, 2048.0)] {
            assert_maps(true, bits, 0, 0.0, 0.0);
            assert_maps(true, bits, 0, max, 1.0);
            for chroma in [1, 2] {
                assert_maps(true, bits, chroma, centre, 0.0);
                assert_maps(true, bits, chroma, max, (max - centre) / max);
            }
        }
    }

    #[test]
    fn bt709_needs_no_gamut_conversion() {
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        assert_close(gamut_to_bt709(Primaries::Bt709), identity, 1e-12);
    }

    #[test]
    fn bt2020_converts_as_bt2407_publishes() {
        // ITU-R BT.2407-0: the BT.2020 to BT.709 matrix to four decimals.
        let expected = [
            [1.6605, -0.5876, -0.0728],
            [-0.1246, 1.1329, -0.0083],
            [-0.0182, -0.1006, 1.1187],
        ];
        assert_close(gamut_to_bt709(Primaries::Bt2020), expected, 1e-4);
    }

    #[test]
    fn white_stays_white_in_every_gamut() {
        for primaries in ALL_PRIMARIES {
            for row in gamut_to_bt709(primaries) {
                let sum: f64 = row.iter().sum();
                assert!(
                    (sum - 1.0).abs() < 1e-9,
                    "{primaries:?}: {row:?} sums to {sum}"
                );
            }
        }
    }

    #[test]
    fn every_gamut_matrix_derives_from_its_chromaticities() {
        for primaries in ALL_PRIMARIES {
            assert_close(
                gamut_to_bt709(primaries),
                derive::to_bt709(primaries),
                1e-12,
            );
        }
    }

    #[test]
    fn soft_clip_preserves_in_gamut_and_clamps_extreme_luminance() {
        let assert_rgb = |actual: [f64; 3], expected: [f64; 3]| {
            for (a, e) in actual.into_iter().zip(expected) {
                assert!((a - e).abs() < 1e-12, "{actual:?} != {expected:?}");
            }
        };
        for rgb in [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.2, 0.5, 0.8]] {
            assert_rgb(soft_clip(rgb), rgb);
        }
        for dark in [[-0.5, -0.1, -0.2], [0.1, -0.1, 0.0], [0.0, -0.01, 0.0]] {
            assert_rgb(soft_clip(dark), [0.0, 0.0, 0.0]);
        }
        for bright in [[1.5, 1.2, 1.0], [1.0, 1.05, 0.99]] {
            assert_rgb(soft_clip(bright), [1.0, 1.0, 1.0]);
        }
    }

    #[test]
    fn soft_clip_lifts_negatives_and_pulls_overshoots_keeping_bt709_luminance() {
        let luma = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];

        // Negative channel only (all channels <= 1): minimum lifted to 0, luminance kept.
        let neg_only = [0.8, 0.5, -0.3];
        let clipped_neg = soft_clip(neg_only);
        assert!(clipped_neg.iter().all(|&v| (0.0..=1.0).contains(&v)));
        assert!(clipped_neg[2].abs() < 1e-12, "{clipped_neg:?}");
        assert!((luma(clipped_neg) - luma(neg_only)).abs() < 1e-12);

        // Channel above 1 only (all channels >= 0): maximum pulled to 1, luminance kept.
        let high_only = [1.4, 0.2, 0.1];
        let clipped_high = soft_clip(high_only);
        assert!(clipped_high.iter().all(|&v| (0.0..=1.0).contains(&v)));
        assert!((clipped_high[0] - 1.0).abs() < 1e-12, "{clipped_high:?}");
        assert!((luma(clipped_high) - luma(high_only)).abs() < 1e-12);

        // Pure BT.2020 primaries have both negative channels and channels above 1 in BT.709.
        let m = gamut_to_bt709(Primaries::Bt2020);
        for primary in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
            let mapped =
                m.map(|row| row[0] * primary[0] + row[1] * primary[1] + row[2] * primary[2]);
            let clipped = soft_clip(mapped);
            assert!(
                clipped.iter().all(|&v| (0.0..=1.0).contains(&v)),
                "{primary:?} -> {clipped:?}"
            );
            let before = luma(mapped);
            let after = luma(clipped);
            assert!(
                (after - before).abs() < 1e-12,
                "{primary:?}: luma changed {before} -> {after}"
            );
            let touches_boundary = clipped
                .iter()
                .any(|&v| v.abs() < 1e-12 || (v - 1.0).abs() < 1e-12);
            assert!(touches_boundary, "{primary:?} -> {clipped:?}");
        }
    }

    /// The gamut matrices derived from the chromaticities of ITU-T H.273 (table 2), as SMPTE RP 177 forms them,
    /// with the Bradford adaptation for DCI-P3's white. The constants in the module must match these.
    mod derive {
        use super::{Grid, Primaries};

        /// D65, the white of every primaries here but DCI-P3.
        const D65: [f64; 2] = [0.3127, 0.3290];
        /// The DCI white (SMPTE RP 431-2).
        const DCI_WHITE: [f64; 2] = [0.314, 0.351];
        /// The Bradford cone response matrix (Lindbloom, "Chromatic Adaptation").
        const BRADFORD: Grid = [
            [0.8951, 0.2664, -0.1614],
            [-0.7502, 1.7135, 0.0367],
            [0.0389, -0.0685, 1.0296],
        ];

        /// The red, green and blue primaries and the white, as xy.
        fn chromaticities(primaries: Primaries) -> ([[f64; 2]; 3], [f64; 2]) {
            let p3 = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]];
            match primaries {
                Primaries::Bt601Pal => ([[0.64, 0.33], [0.29, 0.60], [0.15, 0.06]], D65),
                Primaries::Bt601Ntsc => ([[0.630, 0.340], [0.310, 0.595], [0.155, 0.070]], D65),
                Primaries::Bt709 => ([[0.64, 0.33], [0.30, 0.60], [0.15, 0.06]], D65),
                Primaries::Bt2020 => ([[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]], D65),
                Primaries::DciP3 => (p3, DCI_WHITE),
                Primaries::DisplayP3 => (p3, D65),
            }
        }

        /// XYZ of a chromaticity at Y = 1.
        fn xyz([x, y]: [f64; 2]) -> [f64; 3] {
            [x / y, 1.0, (1.0 - x - y) / y]
        }

        fn apply(m: Grid, v: [f64; 3]) -> [f64; 3] {
            m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
        }

        fn multiply(a: Grid, b: Grid) -> Grid {
            a.map(|row| {
                std::array::from_fn(|j| row[0] * b[0][j] + row[1] * b[1][j] + row[2] * b[2][j])
            })
        }

        /// The adjugate over the determinant; cyclic indices give each cofactor its sign.
        fn invert(m: Grid) -> Grid {
            let cofactor = |r: usize, c: usize| {
                let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
                m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
            };
            let det: f64 = (0..3).map(|c| m[0][c] * cofactor(0, c)).sum();
            std::array::from_fn(|r| std::array::from_fn(|c| cofactor(c, r) / det))
        }

        /// Linear RGB to XYZ (SMPTE RP 177).
        fn rgb_to_xyz(primaries: [[f64; 2]; 3], white: [f64; 2]) -> Grid {
            let [r, g, b] = primaries.map(xyz);
            let columns = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
            let gains = apply(invert(columns), xyz(white));
            columns.map(|row| [row[0] * gains[0], row[1] * gains[1], row[2] * gains[2]])
        }

        /// XYZ seen under `from` to XYZ seen under `to` (Bradford).
        fn adapt(from: [f64; 2], to: [f64; 2]) -> Grid {
            let (source, target) = (apply(BRADFORD, xyz(from)), apply(BRADFORD, xyz(to)));
            let gains = [
                [target[0] / source[0], 0.0, 0.0],
                [0.0, target[1] / source[1], 0.0],
                [0.0, 0.0, target[2] / source[2]],
            ];
            multiply(invert(BRADFORD), multiply(gains, BRADFORD))
        }

        pub(super) fn to_bt709(primaries: Primaries) -> Grid {
            let (bt709, _) = chromaticities(Primaries::Bt709);
            let (from, white) = chromaticities(primaries);
            let to_xyz = multiply(adapt(white, D65), rgb_to_xyz(from, white));
            multiply(invert(rgb_to_xyz(bt709, D65)), to_xyz)
        }
    }
}
