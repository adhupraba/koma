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
}

/// Where a channel sits in the room; one variant per FFmpeg native channel position, plus `Unknown`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChannelPosition {
    /// front left.
    FrontLeft,
    /// front right.
    FrontRight,
    /// front centre.
    FrontCentre,
    /// low frequency.
    LowFrequency,
    /// back left.
    BackLeft,
    /// back right.
    BackRight,
    /// front left of centre.
    FrontLeftOfCentre,
    /// front right of centre.
    FrontRightOfCentre,
    /// back centre.
    BackCentre,
    /// side left.
    SideLeft,
    /// side right.
    SideRight,
    /// top centre.
    TopCentre,
    /// top front left.
    TopFrontLeft,
    /// top front centre.
    TopFrontCentre,
    /// top front right.
    TopFrontRight,
    /// top back left.
    TopBackLeft,
    /// top back centre.
    TopBackCentre,
    /// top back right.
    TopBackRight,
    /// stereo left.
    StereoLeft,
    /// stereo right.
    StereoRight,
    /// wide left.
    WideLeft,
    /// wide right.
    WideRight,
    /// surround direct left.
    SurroundDirectLeft,
    /// surround direct right.
    SurroundDirectRight,
    /// low frequency2.
    LowFrequency2,
    /// top side left.
    TopSideLeft,
    /// top side right.
    TopSideRight,
    /// bottom front centre.
    BottomFrontCentre,
    /// bottom front left.
    BottomFrontLeft,
    /// bottom front right.
    BottomFrontRight,
    /// side surround left.
    SideSurroundLeft,
    /// side surround right.
    SideSurroundRight,
    /// top surround left.
    TopSurroundLeft,
    /// top surround right.
    TopSurroundRight,
    /// unknown.
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_per_sample_follows_bit_depth() {
        assert_eq!(PixelFormat::Yuv420p.bytes_per_sample(), Some(1));
        assert_eq!(PixelFormat::Yuv444p.bytes_per_sample(), Some(1));
        assert_eq!(PixelFormat::Yuv420p10.bytes_per_sample(), Some(2));
        assert_eq!(PixelFormat::Yuv422p12.bytes_per_sample(), Some(2));
        assert_eq!(PixelFormat::Other.bytes_per_sample(), None);
    }

    #[test]
    fn plane_rows_follow_the_subsampling() {
        assert_eq!(PixelFormat::Yuv420p.plane_rows(0, 241), Some(241));
        assert_eq!(PixelFormat::Yuv420p.plane_rows(1, 241), Some(121));
        assert_eq!(PixelFormat::Yuv420p10.plane_rows(2, 240), Some(120));
        assert_eq!(PixelFormat::Yuv422p.plane_rows(1, 241), Some(241));
        assert_eq!(PixelFormat::Yuv444p12.plane_rows(2, 7), Some(7));
        assert_eq!(PixelFormat::Yuv420p.plane_rows(3, 240), None);
        assert_eq!(PixelFormat::Other.plane_rows(0, 240), None);
    }

    #[test]
    fn unspecified_colour_is_the_default() {
        let colour = ColourDescription::default();
        assert_eq!(colour.matrix, ColourMatrix::Unspecified);
        assert_eq!(colour.range, ColourRange::Unspecified);
        assert_eq!(colour.primaries, ColourPrimaries::Unspecified);
        assert_eq!(colour.transfer, ColourTransfer::Unspecified);
    }
}
