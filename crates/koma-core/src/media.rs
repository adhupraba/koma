//! Picture, colour and channel vocabulary shared by decoders, renderers and the audio path. Names only: no
//! FFmpeg values (ADR-0019).

/// The memory layout of a decoded picture: planar YUV, 8-bit, or 10/12-bit little-endian in 16 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PixelFormat {
    /// 4:2:0, 8 bits.
    Yuv420p,
    /// 4:2:2, 8 bits.
    Yuv422p,
    /// 4:4:4, 8 bits.
    Yuv444p,
    /// 4:2:0, 10 bits in 16.
    Yuv420p10,
    /// 4:2:2, 10 bits in 16.
    Yuv422p10,
    /// 4:4:4, 10 bits in 16.
    Yuv444p10,
    /// 4:2:0, 12 bits in 16.
    Yuv420p12,
    /// 4:2:2, 12 bits in 16.
    Yuv422p12,
    /// 4:4:4, 12 bits in 16.
    Yuv444p12,
    /// Any layout Koma does not handle.
    Other,
}

impl PixelFormat {
    /// Bytes per sample in each plane, or `None` for [`PixelFormat::Other`].
    #[must_use]
    pub const fn bytes_per_sample(self) -> Option<usize> {
        match self {
            PixelFormat::Yuv420p | PixelFormat::Yuv422p | PixelFormat::Yuv444p => Some(1),
            PixelFormat::Yuv420p10
            | PixelFormat::Yuv422p10
            | PixelFormat::Yuv444p10
            | PixelFormat::Yuv420p12
            | PixelFormat::Yuv422p12
            | PixelFormat::Yuv444p12 => Some(2),
            PixelFormat::Other => None,
        }
    }

    /// The bytes of one row that hold samples of `plane` (0 luma, 1 and 2 chroma) in a picture `width` samples wide, or `None`
    /// for a plane the format does not have and for [`PixelFormat::Other`].
    #[must_use]
    pub const fn plane_row_bytes(self, plane: usize, width: u32) -> Option<usize> {
        let whole = matches!(
            self,
            PixelFormat::Yuv444p | PixelFormat::Yuv444p10 | PixelFormat::Yuv444p12
        );
        let samples = match plane {
            1 | 2 if !whole => width.div_ceil(2),
            0..=2 => width,
            _ => return None,
        };
        match self.bytes_per_sample() {
            Some(bytes) => Some(samples as usize * bytes),
            None => None,
        }
    }

    /// The number of rows in `plane` (0 luma, 1 and 2 chroma) of a picture `height` rows high, or `None` for
    /// a plane the format does not have and for [`PixelFormat::Other`].
    #[must_use]
    pub const fn plane_rows(self, plane: usize, height: u32) -> Option<u32> {
        let halved = match self {
            PixelFormat::Yuv420p | PixelFormat::Yuv420p10 | PixelFormat::Yuv420p12 => true,
            PixelFormat::Yuv422p
            | PixelFormat::Yuv444p
            | PixelFormat::Yuv422p10
            | PixelFormat::Yuv444p10
            | PixelFormat::Yuv422p12
            | PixelFormat::Yuv444p12 => false,
            PixelFormat::Other => return None,
        };
        match plane {
            1 | 2 if halved => Some(height.div_ceil(2)),
            0..=2 => Some(height),
            _ => None,
        }
    }
}

/// The matrix that turns YUV into RGB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColourMatrix {
    /// Not stated by the stream.
    #[default]
    Unspecified,
    /// RGB or GBR; no conversion.
    Identity,
    /// BT.709.
    Bt709,
    /// BT.601.
    Bt601,
    /// BT.2020, non-constant luminance.
    Bt2020Ncl,
    /// BT.2020, constant luminance.
    Bt2020Cl,
    /// `ICtCp`.
    ICtCp,
    /// Any other matrix.
    Other,
}

/// Whether samples use the limited (studio) or full range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColourRange {
    /// Not stated by the stream.
    #[default]
    Unspecified,
    /// Limited (studio) range.
    Limited,
    /// Full range.
    Full,
}

/// The chromaticities of the red, green and blue primaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColourPrimaries {
    /// Not stated by the stream.
    #[default]
    Unspecified,
    /// BT.709.
    Bt709,
    /// BT.601 (625-line).
    Bt601Pal,
    /// BT.601 (525-line).
    Bt601Ntsc,
    /// BT.2020.
    Bt2020,
    /// DCI-P3.
    DciP3,
    /// Display P3.
    DisplayP3,
    /// Any other primaries.
    Other,
}

/// The transfer curve between light and signal values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColourTransfer {
    /// Not stated by the stream.
    #[default]
    Unspecified,
    /// BT.709 (also the same BT.601 and BT.2020 curve).
    Bt709,
    /// sRGB.
    Srgb,
    /// Linear light.
    Linear,
    /// SMPTE ST 2084 (PQ).
    Pq,
    /// Hybrid log-gamma.
    Hlg,
    /// Any other curve.
    Other,
}

/// Where the chroma samples sit relative to the luma samples of a subsampled picture.
///
/// The codecs named on the variants are those whose default the variant is, as the comments on `AVChromaLocation`
/// in FFmpeg's `libavutil/pixfmt.h` list them (FFmpeg 9.1, checked 2026-12-13).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChromaLocation {
    /// Not stated by the stream.
    #[default]
    Unspecified,
    /// Horizontally co-sited with the left luma sample, vertically centred (MPEG-2 and MPEG-4 4:2:0, H.264 4:2:0).
    Left,
    /// Centred between luma samples in both directions (MPEG-1, JPEG and H.263 4:2:0).
    Centre,
    /// Co-sited with the top-left luma sample (ITU-R BT.601, SMPTE 274M and 296M, DV 4:1:1, MPEG-2 4:2:2).
    TopLeft,
    /// Horizontally centred, vertically co-sited with the top luma row.
    Top,
    /// Co-sited with the bottom-left luma sample.
    BottomLeft,
    /// Horizontally centred, vertically co-sited with the bottom luma row.
    Bottom,
}

/// How a stream describes its colour; every part may be unspecified.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ColourDescription {
    /// The YUV to RGB matrix.
    pub matrix: ColourMatrix,
    /// The sample range.
    pub range: ColourRange,
    /// The primaries.
    pub primaries: ColourPrimaries,
    /// The transfer curve.
    pub transfer: ColourTransfer,
    /// Where the chroma samples sit.
    pub chroma: ChromaLocation,
}

/// A point in the CIE 1931 xy chromaticity diagram.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chromaticity {
    /// The x coordinate.
    pub x: f32,
    /// The y coordinate.
    pub y: f32,
}

/// The display a film was mastered on (SMPTE ST 2086).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MasteringDisplay {
    /// The red primary.
    pub red: Chromaticity,
    /// The green primary.
    pub green: Chromaticity,
    /// The blue primary.
    pub blue: Chromaticity,
    /// The white point.
    pub white: Chromaticity,
    /// The darkest luminance, in cd/m².
    pub min_nits: f32,
    /// The brightest luminance, in cd/m².
    pub max_nits: f32,
}

/// Content light level (CTA-861.3), both values in cd/m².
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ContentLight {
    /// The brightest single pixel in the film (`MaxCLL`).
    pub max_cll: u16,
    /// The brightest frame average in the film (`MaxFALL`).
    pub max_fall: u16,
}

/// The HDR metadata a stream or frame may carry; either part may be absent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HdrMetadata {
    /// The mastering display, when stated.
    pub mastering: Option<MasteringDisplay>,
    /// The content light level, when stated.
    pub content_light: Option<ContentLight>,
}

/// Where a channel sits in the room; one variant per FFmpeg native channel position (ids 0–17, 29–44 and 61–62), plus `Unknown`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChannelPosition {
    /// Front left speaker.
    FrontLeft,
    /// Front right speaker.
    FrontRight,
    /// Front centre speaker.
    FrontCentre,
    /// Low-frequency effects channel.
    LowFrequency,
    /// Back left speaker.
    BackLeft,
    /// Back right speaker.
    BackRight,
    /// Front speaker between front left and front centre.
    FrontLeftOfCentre,
    /// Front speaker between front right and front centre.
    FrontRightOfCentre,
    /// Back centre speaker.
    BackCentre,
    /// Side left speaker.
    SideLeft,
    /// Side right speaker.
    SideRight,
    /// Overhead speaker above the listener.
    TopCentre,
    /// Raised front left speaker.
    TopFrontLeft,
    /// Raised front centre speaker.
    TopFrontCentre,
    /// Raised front right speaker.
    TopFrontRight,
    /// Raised back left speaker.
    TopBackLeft,
    /// Raised back centre speaker.
    TopBackCentre,
    /// Raised back right speaker.
    TopBackRight,
    /// Left channel of a stereo downmix.
    StereoLeft,
    /// Right channel of a stereo downmix.
    StereoRight,
    /// Wide front left speaker, outside the front left.
    WideLeft,
    /// Wide front right speaker, outside the front right.
    WideRight,
    /// Left surround speaker that plays direct, unprocessed sound.
    SurroundDirectLeft,
    /// Right surround speaker that plays direct, unprocessed sound.
    SurroundDirectRight,
    /// Second low-frequency effects channel.
    LowFrequency2,
    /// Raised side left speaker.
    TopSideLeft,
    /// Raised side right speaker.
    TopSideRight,
    /// Front centre speaker below ear level.
    BottomFrontCentre,
    /// Front left speaker below ear level.
    BottomFrontLeft,
    /// Front right speaker below ear level.
    BottomFrontRight,
    /// Left side surround speaker, 90 degrees to the left.
    SideSurroundLeft,
    /// Right side surround speaker, 90 degrees to the right.
    SideSurroundRight,
    /// Raised left surround speaker, 110 degrees to the left.
    TopSurroundLeft,
    /// Raised right surround speaker, 110 degrees to the right.
    TopSurroundRight,
    /// Left ear signal of a binaural (headphone) mix.
    BinauralLeft,
    /// Right ear signal of a binaural (headphone) mix.
    BinauralRight,
    /// A channel whose position is not known.
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    use PixelFormat as F;

    /// Every YUV format: (format, bytes per sample, chroma is halved vertically).
    const YUV: [(PixelFormat, usize, bool); 9] = [
        (F::Yuv420p, 1, true),
        (F::Yuv422p, 1, false),
        (F::Yuv444p, 1, false),
        (F::Yuv420p10, 2, true),
        (F::Yuv422p10, 2, false),
        (F::Yuv444p10, 2, false),
        (F::Yuv420p12, 2, true),
        (F::Yuv422p12, 2, false),
        (F::Yuv444p12, 2, false),
    ];

    #[test]
    fn bytes_per_sample_follows_bit_depth() {
        for (format, bytes, _) in YUV {
            assert_eq!(format.bytes_per_sample(), Some(bytes), "{format:?}");
        }
        assert_eq!(F::Other.bytes_per_sample(), None);
    }

    #[test]
    fn plane_rows_follow_the_subsampling() {
        for (format, _, halved) in YUV {
            let chroma = if halved { 121 } else { 241 };
            assert_eq!(format.plane_rows(0, 241), Some(241), "{format:?}");
            assert_eq!(format.plane_rows(1, 241), Some(chroma), "{format:?}");
            assert_eq!(format.plane_rows(2, 241), Some(chroma), "{format:?}");
            assert_eq!(format.plane_rows(3, 241), None, "{format:?}");
        }
        assert_eq!(F::Other.plane_rows(0, 240), None);
    }

    #[test]
    fn rows_hold_the_samples_of_their_plane() {
        for (format, bytes, _) in YUV {
            let whole = matches!(format, F::Yuv444p | F::Yuv444p10 | F::Yuv444p12);
            let chroma = if whole { 321 } else { 161 };
            assert_eq!(
                format.plane_row_bytes(0, 321),
                Some(321 * bytes),
                "{format:?}"
            );
            for plane in [1, 2] {
                let row = format.plane_row_bytes(plane, 321);
                assert_eq!(row, Some(chroma * bytes), "{format:?}");
            }
            assert_eq!(format.plane_row_bytes(3, 321), None, "{format:?}");
        }
        assert_eq!(F::Other.plane_row_bytes(0, 320), None);
    }

    #[test]
    fn unspecified_colour_is_the_default() {
        let colour = ColourDescription::default();
        assert_eq!(colour.matrix, ColourMatrix::Unspecified);
        assert_eq!(colour.range, ColourRange::Unspecified);
        assert_eq!(colour.primaries, ColourPrimaries::Unspecified);
        assert_eq!(colour.transfer, ColourTransfer::Unspecified);
        assert_eq!(colour.chroma, ChromaLocation::Unspecified);
    }

    #[test]
    fn chroma_location_defaults_to_unspecified() {
        assert_eq!(ChromaLocation::default(), ChromaLocation::Unspecified);
    }

    #[test]
    fn hdr_metadata_is_absent_by_default() {
        let hdr = HdrMetadata::default();
        assert_eq!(hdr.mastering, None);
        assert_eq!(hdr.content_light, None);
    }

    #[test]
    fn hdr_metadata_carries_its_parts() {
        let point = Chromaticity { x: 0.3, y: 0.6 };
        let hdr = HdrMetadata {
            mastering: Some(MasteringDisplay {
                red: point,
                green: point,
                blue: point,
                white: point,
                min_nits: 0.005,
                max_nits: 1000.0,
            }),
            content_light: Some(ContentLight {
                max_cll: 1000,
                max_fall: 400,
            }),
        };
        let copy = hdr;
        assert_eq!(copy, hdr);
        assert_eq!(copy.content_light.map(|c| c.max_fall), Some(400));
        assert_eq!(copy.mastering.map(|m| m.max_nits), Some(1000.0));
    }
}
