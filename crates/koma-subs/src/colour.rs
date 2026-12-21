//! ASS `YCbCrMatrix` colour adjustment for rendered subtitle bitmaps.
//!
//! Classic ASS files assume colours undergo an RGB -> header YCbCr -> video RGB round trip.
//! Koma composes both affine maps in `f64` and rounds once (ADR-0052).

use koma_core::{ColourMatrix, ColourRange};

use crate::AssMatrix;

/// YUV colour matrix of the target video stream.
///
/// Koma renders only YUV pixel formats, so there is no RGB or SMPTE 240M video variant.
/// Callers in step 6c map `koma_render::colour::Resolved.matrix` (`Matrix::Bt601`, `Bt709`,
/// `Bt2020`) directly onto this enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoMatrix {
    /// ITU-R BT.601.
    Bt601,
    /// ITU-R BT.709.
    Bt709,
    /// ITU-R BT.2020.
    Bt2020,
}

/// Resolved video matrix and range passed to `SubtitleCanvas::compose`.
///
/// Callers in step 6c build this from `koma_render::colour::Resolved` (`Matrix::Bt601`/`Bt709`/
/// `Bt2020` -> [`VideoMatrix`], `full_range: resolved.full_range`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoColour {
    /// Matrix coefficients of the video stream.
    pub matrix: VideoMatrix,
    /// `true` for full (PC, 0..255) range; `false` for limited (TV, 16..235) range.
    pub full_range: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct MatrixCoefficients {
    kr: f64,
    kb: f64,
}

const BT601: MatrixCoefficients = MatrixCoefficients {
    kr: 0.299,
    kb: 0.114,
};
const BT709: MatrixCoefficients = MatrixCoefficients {
    kr: 0.2126,
    kb: 0.0722,
};
const BT2020: MatrixCoefficients = MatrixCoefficients {
    kr: 0.2627,
    kb: 0.0593,
};
const SMPTE240M: MatrixCoefficients = MatrixCoefficients {
    kr: 0.212,
    kb: 0.087,
};

const LIMITED_LUMA_MIN: f64 = 16.0;
const LIMITED_LUMA_SPAN: f64 = 219.0;
const LIMITED_CHROMA_EXCURSION: f64 = 224.0;
const FULL_LUMA_MIN: f64 = 0.0;
const FULL_LUMA_SPAN: f64 = 255.0;
const FULL_CHROMA_EXCURSION: f64 = 254.0;
const CHROMA_MID: f64 = 128.0;

fn range_params(full_range: bool) -> (f64, f64, f64) {
    if full_range {
        (FULL_LUMA_MIN, FULL_LUMA_SPAN, FULL_CHROMA_EXCURSION)
    } else {
        (
            LIMITED_LUMA_MIN,
            LIMITED_LUMA_SPAN,
            LIMITED_CHROMA_EXCURSION,
        )
    }
}

fn video_coefficients(matrix: VideoMatrix) -> MatrixCoefficients {
    match matrix {
        VideoMatrix::Bt601 => BT601,
        VideoMatrix::Bt709 => BT709,
        VideoMatrix::Bt2020 => BT2020,
    }
}

fn header_spec(header: AssMatrix) -> Option<(MatrixCoefficients, bool)> {
    match header {
        AssMatrix::Default | AssMatrix::Bt601Tv => Some((BT601, false)),
        AssMatrix::Bt601Pc => Some((BT601, true)),
        AssMatrix::Bt709Tv => Some((BT709, false)),
        AssMatrix::Bt709Pc => Some((BT709, true)),
        AssMatrix::Smpte240mTv => Some((SMPTE240M, false)),
        AssMatrix::Smpte240mPc => Some((SMPTE240M, true)),
        AssMatrix::None | AssMatrix::Unknown | AssMatrix::FccTv | AssMatrix::FccPc => None,
    }
}

fn to_u8(value: f64) -> u8 {
    // Clamped to 0..=255 before truncating to u8.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let byte = (value * 255.0).round().clamp(0.0, 255.0) as u8;
    byte
}

/// Maps explicit `koma-core` matrix and range tags to [`VideoColour`].
///
/// Returns `None` for unresolved or non-YUV matrices (`Unspecified`, `Identity`, `ICtCp`,
/// `Other`), forcing the caller to resolve the video matrix first. `ColourRange::Unspecified`
/// maps to limited range (`full_range: false`).
#[must_use]
pub fn video_colour(matrix: ColourMatrix, range: ColourRange) -> Option<VideoColour> {
    let matrix = match matrix {
        ColourMatrix::Bt601 => VideoMatrix::Bt601,
        ColourMatrix::Bt709 => VideoMatrix::Bt709,
        ColourMatrix::Bt2020Ncl | ColourMatrix::Bt2020Cl => VideoMatrix::Bt2020,
        _ => return None,
    };
    let full_range = matches!(range, ColourRange::Full);
    Some(VideoColour { matrix, full_range })
}

/// Adjusts a straight sRGB subtitle colour for an ASS script's `YCbCr Matrix` header over
/// `video`, composing the RGB -> header YCbCr -> video RGB affine maps in `f64` and rounding
/// once.
#[cfg_attr(not(test), allow(dead_code))] // consumed by canvas.rs in PR 6b-2c
pub(crate) fn mangle_colour(rgb: [u8; 3], header: AssMatrix, video: VideoColour) -> [u8; 3] {
    let Some((src, src_full)) = header_spec(header) else {
        return rgb;
    };
    let dst = video_coefficients(video.matrix);
    if src == dst && src_full == video.full_range {
        return rgb;
    }

    let r = f64::from(rgb[0]) / 255.0;
    let g = f64::from(rgb[1]) / 255.0;
    let b = f64::from(rgb[2]) / 255.0;

    let src_kg = 1.0 - src.kr - src.kb;
    let y_src = src.kr * r + src_kg * g + src.kb * b;
    let src_u = (b - y_src) / (2.0 * (1.0 - src.kb));
    let src_v = (r - y_src) / (2.0 * (1.0 - src.kr));

    let (src_ymin, src_yspan, src_cexc) = range_params(src_full);
    let (dst_ymin, dst_yspan, dst_cexc) = range_params(video.full_range);

    let y_code = src_ymin + src_yspan * y_src;
    let u_code = CHROMA_MID + src_cexc * src_u;
    let v_code = CHROMA_MID + src_cexc * src_v;

    let y_dst = (y_code - dst_ymin) / dst_yspan;
    let dst_u = (u_code - CHROMA_MID) / dst_cexc;
    let dst_v = (v_code - CHROMA_MID) / dst_cexc;

    let dst_kg = 1.0 - dst.kr - dst.kb;
    let r_out = y_dst + 2.0 * (1.0 - dst.kr) * dst_v;
    let b_out = y_dst + 2.0 * (1.0 - dst.kb) * dst_u;
    let g_out = (y_dst - dst.kr * r_out - dst.kb * b_out) / dst_kg;

    [to_u8(r_out), to_u8(g_out), to_u8(b_out)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const BT601_TV: VideoColour = VideoColour {
        matrix: VideoMatrix::Bt601,
        full_range: false,
    };
    const BT709_TV: VideoColour = VideoColour {
        matrix: VideoMatrix::Bt709,
        full_range: false,
    };
    const BT709_PC: VideoColour = VideoColour {
        matrix: VideoMatrix::Bt709,
        full_range: true,
    };
    const BT2020_TV: VideoColour = VideoColour {
        matrix: VideoMatrix::Bt2020,
        full_range: false,
    };

    #[test]
    fn matching_matrix_and_range_leaves_colour_alone() {
        for (header, video) in [
            (AssMatrix::Bt709Tv, BT709_TV),
            (AssMatrix::Bt709Pc, BT709_PC),
            (AssMatrix::Bt601Tv, BT601_TV),
            (
                AssMatrix::Bt601Pc,
                VideoColour {
                    matrix: VideoMatrix::Bt601,
                    full_range: true,
                },
            ),
        ] {
            for colour in [[255, 0, 0], [0, 255, 0], [0, 0, 255], [128, 64, 192]] {
                assert_eq!(mangle_colour(colour, header, video), colour);
            }
        }
    }

    #[test]
    fn none_unknown_and_fcc_leave_colour_alone() {
        for header in [
            AssMatrix::None,
            AssMatrix::Unknown,
            AssMatrix::FccTv,
            AssMatrix::FccPc,
        ] {
            for colour in [[255, 0, 0], [128, 128, 128], [12, 34, 56]] {
                assert_eq!(mangle_colour(colour, header, BT709_TV), colour);
                assert_eq!(mangle_colour(colour, header, BT601_TV), colour);
            }
        }
    }

    #[test]
    fn unspecified_range_is_limited() {
        assert_eq!(
            video_colour(ColourMatrix::Bt709, ColourRange::Unspecified),
            Some(BT709_TV)
        );
        assert_eq!(
            video_colour(ColourMatrix::Bt601, ColourRange::Unspecified),
            Some(BT601_TV)
        );
    }

    #[test]
    fn video_colour_maps_explicit_matrices_and_rejects_unresolved() {
        assert_eq!(
            video_colour(ColourMatrix::Bt601, ColourRange::Limited),
            Some(BT601_TV)
        );
        assert_eq!(
            video_colour(ColourMatrix::Bt601, ColourRange::Full),
            Some(VideoColour {
                matrix: VideoMatrix::Bt601,
                full_range: true,
            })
        );
        assert_eq!(
            video_colour(ColourMatrix::Bt709, ColourRange::Limited),
            Some(BT709_TV)
        );
        assert_eq!(
            video_colour(ColourMatrix::Bt709, ColourRange::Full),
            Some(BT709_PC)
        );
        assert_eq!(
            video_colour(ColourMatrix::Bt2020Ncl, ColourRange::Limited),
            Some(BT2020_TV)
        );
        assert_eq!(
            video_colour(ColourMatrix::Bt2020Cl, ColourRange::Full),
            Some(VideoColour {
                matrix: VideoMatrix::Bt2020,
                full_range: true,
            })
        );
        for unresolved in [
            ColourMatrix::Unspecified,
            ColourMatrix::Identity,
            ColourMatrix::ICtCp,
            ColourMatrix::Other,
        ] {
            assert_eq!(video_colour(unresolved, ColourRange::Limited), None);
        }
    }

    #[test]
    fn unresolved_matrix_must_be_resolved_by_the_caller() {
        assert_eq!(
            video_colour(ColourMatrix::Unspecified, ColourRange::Full),
            None
        );
        assert_eq!(
            video_colour(ColourMatrix::Identity, ColourRange::Limited),
            None
        );
    }

    #[test]
    fn missing_header_mangles_like_bt601_tv() {
        assert_eq!(
            mangle_colour([255, 0, 0], AssMatrix::Default, BT709_TV),
            [255, 25, 0]
        );
        assert_eq!(
            mangle_colour([255, 0, 0], AssMatrix::Default, BT709_TV),
            mangle_colour([255, 0, 0], AssMatrix::Bt601Tv, BT709_TV)
        );
    }

    #[test]
    fn bt709_tv_mangles_bt601_limited_video() {
        assert_eq!(
            mangle_colour([255, 0, 0], AssMatrix::Bt709Tv, BT601_TV),
            [233, 0, 2]
        );
        assert_eq!(
            mangle_colour([0, 255, 0], AssMatrix::Bt709Tv, BT601_TV),
            [20, 255, 8]
        );
        assert_eq!(
            mangle_colour([0, 0, 255], AssMatrix::Bt709Tv, BT601_TV),
            [2, 0, 244]
        );
        assert_eq!(
            mangle_colour([255, 255, 255], AssMatrix::Bt709Tv, BT601_TV),
            [255, 255, 255]
        );
        assert_eq!(
            mangle_colour([128, 128, 128], AssMatrix::Bt709Tv, BT601_TV),
            [128, 128, 128]
        );
    }

    #[test]
    fn range_mismatch_is_adjusted() {
        assert_eq!(
            mangle_colour([128, 128, 128], AssMatrix::Bt709Pc, BT709_TV),
            [130, 130, 130]
        );
        assert_eq!(
            mangle_colour([255, 0, 0], AssMatrix::Bt709Tv, BT709_PC),
            [240, 15, 15]
        );
    }

    #[test]
    fn neutral_inputs_keep_neutral_channels() {
        let headers = [
            AssMatrix::Default,
            AssMatrix::Bt601Tv,
            AssMatrix::Bt601Pc,
            AssMatrix::Bt709Tv,
            AssMatrix::Bt709Pc,
            AssMatrix::Smpte240mTv,
            AssMatrix::Smpte240mPc,
            AssMatrix::None,
            AssMatrix::Unknown,
            AssMatrix::FccTv,
            AssMatrix::FccPc,
        ];
        for header in headers {
            for matrix in [VideoMatrix::Bt601, VideoMatrix::Bt709, VideoMatrix::Bt2020] {
                for full_range in [false, true] {
                    let video = VideoColour { matrix, full_range };
                    for v in [0_u8, 64, 128, 192, 255] {
                        let out = mangle_colour([v, v, v], header, video);
                        assert_eq!(out[0], out[1], "{header:?} -> {video:?} v={v}");
                        assert_eq!(out[1], out[2], "{header:?} -> {video:?} v={v}");
                        if matches!(
                            header,
                            AssMatrix::None
                                | AssMatrix::Unknown
                                | AssMatrix::FccTv
                                | AssMatrix::FccPc
                        ) {
                            assert_eq!(out, [v, v, v]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn smpte240m_header_is_supported() {
        assert_eq!(
            mangle_colour([255, 0, 0], AssMatrix::Smpte240mTv, BT601_TV),
            [233, 0, 2]
        );
        assert_eq!(
            mangle_colour([0, 255, 0], AssMatrix::Smpte240mTv, BT601_TV),
            [20, 255, 5]
        );
        assert_eq!(
            mangle_colour([0, 0, 255], AssMatrix::Smpte240mTv, BT601_TV),
            [2, 0, 248]
        );
        assert_eq!(
            mangle_colour([128, 128, 128], AssMatrix::Smpte240mPc, BT709_TV),
            [130, 130, 130]
        );
    }

    #[test]
    fn bt2020_video_matrix_is_supported() {
        assert_eq!(
            mangle_colour([255, 0, 0], AssMatrix::Bt601Tv, BT2020_TV),
            [255, 10, 0]
        );
        assert_eq!(
            mangle_colour([0, 255, 0], AssMatrix::Bt601Tv, BT2020_TV),
            [0, 225, 0]
        );
        assert_eq!(
            mangle_colour([0, 0, 255], AssMatrix::Bt601Tv, BT2020_TV),
            [0, 20, 255]
        );
    }

    #[test]
    fn illegal_components_clamp_to_u8() {
        assert_eq!(
            mangle_colour([0, 0, 0], AssMatrix::Bt709Tv, BT709_PC),
            [16, 16, 16]
        );
        assert_eq!(
            mangle_colour([0, 0, 0], AssMatrix::Bt709Pc, BT709_TV),
            [0, 0, 0]
        );
        assert_eq!(
            mangle_colour([255, 255, 255], AssMatrix::Bt709Pc, BT709_TV),
            [255, 255, 255]
        );
    }
}
