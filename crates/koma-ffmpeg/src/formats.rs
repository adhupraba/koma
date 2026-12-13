//! Tables that turn FFmpeg's numeric format, colour and channel codes into Koma's types. Every key is a
//! discriminant of the matching `ffmpeg-sys-next` enum, never a bare number.

use std::ffi::{c_int, c_uint};

use ffmpeg_sys_next as sys;
use koma_core::{
    ChannelPosition, ChromaLocation, Chromaticity, ColourDescription, ColourMatrix,
    ColourPrimaries, ColourRange, ColourTransfer, ContentLight, HdrMetadata, MasteringDisplay,
    PixelFormat,
};

/// The value stored for `key`, or `fallback` when the table has no row for it.
fn lookup<K: PartialEq + Copy, T: Copy>(table: &[(K, T)], key: K, fallback: T) -> T {
    table
        .iter()
        .find(|(candidate, _)| *candidate == key)
        .map_or(fallback, |(_, value)| *value)
}

const PIXEL_FORMATS: [(i32, PixelFormat); 9] = [
    (
        sys::AVPixelFormat::AV_PIX_FMT_YUV420P as i32,
        PixelFormat::Yuv420p,
    ),
    (
        sys::AVPixelFormat::AV_PIX_FMT_YUV422P as i32,
        PixelFormat::Yuv422p,
    ),
    (
        sys::AVPixelFormat::AV_PIX_FMT_YUV444P as i32,
        PixelFormat::Yuv444p,
    ),
    (
        sys::AVPixelFormat::AV_PIX_FMT_YUV420P10LE as i32,
        PixelFormat::Yuv420p10,
    ),
    (
        sys::AVPixelFormat::AV_PIX_FMT_YUV422P10LE as i32,
        PixelFormat::Yuv422p10,
    ),
    (
        sys::AVPixelFormat::AV_PIX_FMT_YUV444P10LE as i32,
        PixelFormat::Yuv444p10,
    ),
    (
        sys::AVPixelFormat::AV_PIX_FMT_YUV420P12LE as i32,
        PixelFormat::Yuv420p12,
    ),
    (
        sys::AVPixelFormat::AV_PIX_FMT_YUV422P12LE as i32,
        PixelFormat::Yuv422p12,
    ),
    (
        sys::AVPixelFormat::AV_PIX_FMT_YUV444P12LE as i32,
        PixelFormat::Yuv444p12,
    ),
];

/// The Koma pixel format for FFmpeg's `AVPixelFormat` value `raw`; [`PixelFormat::Other`] for any other.
pub(crate) fn pixel_format(raw: i32) -> PixelFormat {
    lookup(&PIXEL_FORMATS, raw, PixelFormat::Other)
}

/// The type of one audio sample, stored in native byte order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleKind {
    /// Unsigned 8 bits.
    U8,
    /// Signed 16 bits.
    S16,
    /// Signed 32 bits.
    S32,
    /// Signed 64 bits.
    S64,
    /// 32-bit float.
    F32,
    /// 64-bit float.
    F64,
}

impl SampleKind {
    /// The size of one sample in bytes.
    #[must_use]
    pub const fn bytes(self) -> usize {
        match self {
            SampleKind::U8 => 1,
            SampleKind::S16 => 2,
            SampleKind::S32 | SampleKind::F32 => 4,
            SampleKind::S64 | SampleKind::F64 => 8,
        }
    }
}

/// An FFmpeg sample format: the sample type and whether each channel has its own plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleFormat {
    /// The type of one sample.
    pub kind: SampleKind,
    /// `true` when every channel is stored in its own plane; `false` when the channels' samples alternate in one
    /// plane.
    pub planar: bool,
}

/// Each PCM format with its sample type and whether it is planar.
const SAMPLE_FORMATS: [(i32, SampleKind, bool); 12] = [
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_U8 as i32,
        SampleKind::U8,
        false,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_S16 as i32,
        SampleKind::S16,
        false,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_S32 as i32,
        SampleKind::S32,
        false,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_S64 as i32,
        SampleKind::S64,
        false,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_FLT as i32,
        SampleKind::F32,
        false,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_DBL as i32,
        SampleKind::F64,
        false,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_U8P as i32,
        SampleKind::U8,
        true,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_S16P as i32,
        SampleKind::S16,
        true,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_S32P as i32,
        SampleKind::S32,
        true,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_S64P as i32,
        SampleKind::S64,
        true,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_FLTP as i32,
        SampleKind::F32,
        true,
    ),
    (
        sys::AVSampleFormat::AV_SAMPLE_FMT_DBLP as i32,
        SampleKind::F64,
        true,
    ),
];

/// The PCM sample format for FFmpeg's `AVSampleFormat` value `raw`, or `None` for `NONE`, `DSD` and
/// any unknown value.
pub(crate) fn sample_format(raw: i32) -> Option<SampleFormat> {
    SAMPLE_FORMATS
        .iter()
        .find(|(candidate, _, _)| *candidate == raw)
        .map(|&(_, kind, planar)| SampleFormat { kind, planar })
}

/// A stream's colour codes as FFmpeg reports them (`AVColorSpace`, `AVColorRange`, `AVColorPrimaries`,
/// `AVColorTransferCharacteristic` and `AVChromaLocation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawColour {
    /// `AVColorSpace`: the YUV to RGB matrix.
    pub matrix: u32,
    /// `AVColorRange`.
    pub range: u32,
    /// `AVColorPrimaries`.
    pub primaries: u32,
    /// `AVColorTransferCharacteristic`.
    pub transfer: u32,
    /// `AVChromaLocation`.
    pub chroma: u32,
}

const MATRICES: [(u32, ColourMatrix); 8] = [
    (
        sys::AVColorSpace::AVCOL_SPC_RGB as u32,
        ColourMatrix::Identity,
    ),
    (
        sys::AVColorSpace::AVCOL_SPC_BT709 as u32,
        ColourMatrix::Bt709,
    ),
    (
        sys::AVColorSpace::AVCOL_SPC_UNSPECIFIED as u32,
        ColourMatrix::Unspecified,
    ),
    (
        sys::AVColorSpace::AVCOL_SPC_BT470BG as u32,
        ColourMatrix::Bt601,
    ),
    (
        sys::AVColorSpace::AVCOL_SPC_SMPTE170M as u32,
        ColourMatrix::Bt601,
    ),
    (
        sys::AVColorSpace::AVCOL_SPC_BT2020_NCL as u32,
        ColourMatrix::Bt2020Ncl,
    ),
    (
        sys::AVColorSpace::AVCOL_SPC_BT2020_CL as u32,
        ColourMatrix::Bt2020Cl,
    ),
    (
        sys::AVColorSpace::AVCOL_SPC_ICTCP as u32,
        ColourMatrix::ICtCp,
    ),
];

const RANGES: [(u32, ColourRange); 3] = [
    (
        sys::AVColorRange::AVCOL_RANGE_UNSPECIFIED as u32,
        ColourRange::Unspecified,
    ),
    (
        sys::AVColorRange::AVCOL_RANGE_MPEG as u32,
        ColourRange::Limited,
    ),
    (
        sys::AVColorRange::AVCOL_RANGE_JPEG as u32,
        ColourRange::Full,
    ),
];

const PRIMARIES: [(u32, ColourPrimaries); 8] = [
    (
        sys::AVColorPrimaries::AVCOL_PRI_BT709 as u32,
        ColourPrimaries::Bt709,
    ),
    (
        sys::AVColorPrimaries::AVCOL_PRI_UNSPECIFIED as u32,
        ColourPrimaries::Unspecified,
    ),
    (
        sys::AVColorPrimaries::AVCOL_PRI_BT470BG as u32,
        ColourPrimaries::Bt601Pal,
    ),
    (
        sys::AVColorPrimaries::AVCOL_PRI_SMPTE170M as u32,
        ColourPrimaries::Bt601Ntsc,
    ),
    (
        sys::AVColorPrimaries::AVCOL_PRI_SMPTE240M as u32,
        ColourPrimaries::Bt601Ntsc,
    ),
    (
        sys::AVColorPrimaries::AVCOL_PRI_BT2020 as u32,
        ColourPrimaries::Bt2020,
    ),
    (
        sys::AVColorPrimaries::AVCOL_PRI_SMPTE431 as u32,
        ColourPrimaries::DciP3,
    ),
    (
        sys::AVColorPrimaries::AVCOL_PRI_SMPTE432 as u32,
        ColourPrimaries::DisplayP3,
    ),
];

const TRANSFERS: [(u32, ColourTransfer); 9] = [
    (
        sys::AVColorTransferCharacteristic::AVCOL_TRC_BT709 as u32,
        ColourTransfer::Bt709,
    ),
    (
        sys::AVColorTransferCharacteristic::AVCOL_TRC_SMPTE170M as u32,
        ColourTransfer::Bt709,
    ),
    (
        sys::AVColorTransferCharacteristic::AVCOL_TRC_BT2020_10 as u32,
        ColourTransfer::Bt709,
    ),
    (
        sys::AVColorTransferCharacteristic::AVCOL_TRC_BT2020_12 as u32,
        ColourTransfer::Bt709,
    ),
    (
        sys::AVColorTransferCharacteristic::AVCOL_TRC_UNSPECIFIED as u32,
        ColourTransfer::Unspecified,
    ),
    (
        sys::AVColorTransferCharacteristic::AVCOL_TRC_IEC61966_2_1 as u32,
        ColourTransfer::Srgb,
    ),
    (
        sys::AVColorTransferCharacteristic::AVCOL_TRC_LINEAR as u32,
        ColourTransfer::Linear,
    ),
    (
        sys::AVColorTransferCharacteristic::AVCOL_TRC_SMPTE2084 as u32,
        ColourTransfer::Pq,
    ),
    (
        sys::AVColorTransferCharacteristic::AVCOL_TRC_ARIB_STD_B67 as u32,
        ColourTransfer::Hlg,
    ),
];

const CHROMA_LOCATIONS: [(u32, ChromaLocation); 7] = [
    (
        sys::AVChromaLocation::AVCHROMA_LOC_UNSPECIFIED as u32,
        ChromaLocation::Unspecified,
    ),
    (
        sys::AVChromaLocation::AVCHROMA_LOC_LEFT as u32,
        ChromaLocation::Left,
    ),
    (
        sys::AVChromaLocation::AVCHROMA_LOC_CENTER as u32,
        ChromaLocation::Centre,
    ),
    (
        sys::AVChromaLocation::AVCHROMA_LOC_TOPLEFT as u32,
        ChromaLocation::TopLeft,
    ),
    (
        sys::AVChromaLocation::AVCHROMA_LOC_TOP as u32,
        ChromaLocation::Top,
    ),
    (
        sys::AVChromaLocation::AVCHROMA_LOC_BOTTOMLEFT as u32,
        ChromaLocation::BottomLeft,
    ),
    (
        sys::AVChromaLocation::AVCHROMA_LOC_BOTTOM as u32,
        ChromaLocation::Bottom,
    ),
];

/// The chroma siting for FFmpeg's `AVChromaLocation` value `raw`; [`ChromaLocation::Unspecified`] for any other.
pub(crate) fn chroma_location(raw: u32) -> ChromaLocation {
    lookup(&CHROMA_LOCATIONS, raw, ChromaLocation::Unspecified)
}

/// Koma's description of `raw`: a code it does not know becomes `Other` (the range and the chroma siting, which
/// have no `Other`, become `Unspecified`).
pub(crate) fn colour(raw: RawColour) -> ColourDescription {
    ColourDescription {
        matrix: lookup(&MATRICES, raw.matrix, ColourMatrix::Other),
        range: lookup(&RANGES, raw.range, ColourRange::Unspecified),
        primaries: lookup(&PRIMARIES, raw.primaries, ColourPrimaries::Other),
        transfer: lookup(&TRANSFERS, raw.transfer, ColourTransfer::Other),
        chroma: chroma_location(raw.chroma),
    }
}

/// FFmpeg's `AVMasteringDisplayMetadata` (`libavutil/mastering_display_metadata.h`, FFmpeg 9.1), the payload of a
/// frame's `AV_FRAME_DATA_MASTERING_DISPLAY_METADATA` side data. The bindings do not include that header, so the
/// struct is repeated here, field for field.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RawMastering {
    /// The xy chromaticity of the red, green and blue primaries, in that order.
    pub(crate) display_primaries: [[sys::AVRational; 2]; 3],
    /// The xy chromaticity of the white point.
    pub(crate) white_point: [sys::AVRational; 2],
    /// The darkest luminance, in cd/m².
    pub(crate) min_luminance: sys::AVRational,
    /// The brightest luminance, in cd/m².
    pub(crate) max_luminance: sys::AVRational,
    /// Whether the primaries and white point are set.
    pub(crate) has_primaries: c_int,
    /// Whether the luminances are set.
    pub(crate) has_luminance: c_int,
}

/// FFmpeg's `AVContentLightMetadata` (same header), the payload of `AV_FRAME_DATA_CONTENT_LIGHT_LEVEL` side data.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RawContentLight {
    /// `MaxCLL`, in cd/m².
    pub(crate) max_cll: c_uint,
    /// `MaxFALL`, in cd/m².
    pub(crate) max_fall: c_uint,
}

/// The darkest and brightest a stated peak luminance (the mastering display's maximum, `MaxCLL`) may be, in cd/m²;
/// outside, the value is taken as absent.
const PEAK_NITS: (i64, i64) = (50, 10_000);

/// The value of `value`, whose denominator the caller has checked is positive.
#[allow(clippy::cast_possible_truncation)] // f32 holds chromaticities and luminances to far below their precision
fn number(value: sys::AVRational) -> f32 {
    (f64::from(value.num) / f64::from(value.den)) as f32
}

/// The mastering display `raw` describes, or `None` when it lacks its primaries or its luminances, a denominator
/// is not positive, a primary or white-point coordinate is outside 0 to 1, its maximum luminance is outside
/// [`PEAK_NITS`], or its minimum luminance is negative or not below the maximum. Every check is made in integers,
/// without dividing.
fn mastering(raw: &RawMastering) -> Option<MasteringDisplay> {
    let (min, max) = (raw.min_luminance, raw.max_luminance);
    let (low, high) = PEAK_NITS;
    let den = i64::from(max.den);
    let coordinates = || {
        raw.display_primaries
            .iter()
            .flatten()
            .chain(&raw.white_point)
    };
    let valid = raw.has_primaries != 0
        && raw.has_luminance != 0
        && coordinates().chain([&min, &max]).all(|value| value.den > 0)
        && coordinates().all(|value| (0..=value.den).contains(&value.num))
        && (low * den..=high * den).contains(&i64::from(max.num))
        && min.num >= 0
        && i64::from(min.num) * den < i64::from(max.num) * i64::from(min.den);
    let point = |[x, y]: [sys::AVRational; 2]| Chromaticity {
        x: number(x),
        y: number(y),
    };
    valid.then(|| {
        let [red, green, blue] = raw.display_primaries.map(point);
        MasteringDisplay {
            red,
            green,
            blue,
            white: point(raw.white_point),
            min_nits: number(raw.min_luminance),
            max_nits: number(max),
        }
    })
}

/// The content light level `raw` states, or `None` when `MaxCLL` is outside [`PEAK_NITS`] (0 is how a stream
/// says it does not know) or `MaxFALL` does not fit in 16 bits.
fn content_light(raw: RawContentLight) -> Option<ContentLight> {
    let (low, high) = PEAK_NITS;
    u16::try_from(raw.max_cll)
        .ok()
        .filter(|&max_cll| (low..=high).contains(&i64::from(max_cll)))
        .zip(u16::try_from(raw.max_fall).ok())
        .map(|(max_cll, max_fall)| ContentLight { max_cll, max_fall })
}

/// The HDR metadata of a frame with the side data `mastering_display` and `light`; a part that is missing or out of its
/// valid range is absent.
pub(crate) fn hdr(
    mastering_display: Option<RawMastering>,
    light: Option<RawContentLight>,
) -> HdrMetadata {
    HdrMetadata {
        mastering: mastering_display.as_ref().and_then(mastering),
        content_light: light.and_then(content_light),
    }
}

const CHANNELS: [(i32, ChannelPosition); 36] = [
    (
        sys::AVChannel::AV_CHAN_FRONT_LEFT as i32,
        ChannelPosition::FrontLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_FRONT_RIGHT as i32,
        ChannelPosition::FrontRight,
    ),
    (
        sys::AVChannel::AV_CHAN_FRONT_CENTER as i32,
        ChannelPosition::FrontCentre,
    ),
    (
        sys::AVChannel::AV_CHAN_LOW_FREQUENCY as i32,
        ChannelPosition::LowFrequency,
    ),
    (
        sys::AVChannel::AV_CHAN_BACK_LEFT as i32,
        ChannelPosition::BackLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_BACK_RIGHT as i32,
        ChannelPosition::BackRight,
    ),
    (
        sys::AVChannel::AV_CHAN_FRONT_LEFT_OF_CENTER as i32,
        ChannelPosition::FrontLeftOfCentre,
    ),
    (
        sys::AVChannel::AV_CHAN_FRONT_RIGHT_OF_CENTER as i32,
        ChannelPosition::FrontRightOfCentre,
    ),
    (
        sys::AVChannel::AV_CHAN_BACK_CENTER as i32,
        ChannelPosition::BackCentre,
    ),
    (
        sys::AVChannel::AV_CHAN_SIDE_LEFT as i32,
        ChannelPosition::SideLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_SIDE_RIGHT as i32,
        ChannelPosition::SideRight,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_CENTER as i32,
        ChannelPosition::TopCentre,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_FRONT_LEFT as i32,
        ChannelPosition::TopFrontLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_FRONT_CENTER as i32,
        ChannelPosition::TopFrontCentre,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_FRONT_RIGHT as i32,
        ChannelPosition::TopFrontRight,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_BACK_LEFT as i32,
        ChannelPosition::TopBackLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_BACK_CENTER as i32,
        ChannelPosition::TopBackCentre,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_BACK_RIGHT as i32,
        ChannelPosition::TopBackRight,
    ),
    (
        sys::AVChannel::AV_CHAN_STEREO_LEFT as i32,
        ChannelPosition::StereoLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_STEREO_RIGHT as i32,
        ChannelPosition::StereoRight,
    ),
    (
        sys::AVChannel::AV_CHAN_WIDE_LEFT as i32,
        ChannelPosition::WideLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_WIDE_RIGHT as i32,
        ChannelPosition::WideRight,
    ),
    (
        sys::AVChannel::AV_CHAN_SURROUND_DIRECT_LEFT as i32,
        ChannelPosition::SurroundDirectLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_SURROUND_DIRECT_RIGHT as i32,
        ChannelPosition::SurroundDirectRight,
    ),
    (
        sys::AVChannel::AV_CHAN_LOW_FREQUENCY_2 as i32,
        ChannelPosition::LowFrequency2,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_SIDE_LEFT as i32,
        ChannelPosition::TopSideLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_SIDE_RIGHT as i32,
        ChannelPosition::TopSideRight,
    ),
    (
        sys::AVChannel::AV_CHAN_BOTTOM_FRONT_CENTER as i32,
        ChannelPosition::BottomFrontCentre,
    ),
    (
        sys::AVChannel::AV_CHAN_BOTTOM_FRONT_LEFT as i32,
        ChannelPosition::BottomFrontLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_BOTTOM_FRONT_RIGHT as i32,
        ChannelPosition::BottomFrontRight,
    ),
    (
        sys::AVChannel::AV_CHAN_SIDE_SURROUND_LEFT as i32,
        ChannelPosition::SideSurroundLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_SIDE_SURROUND_RIGHT as i32,
        ChannelPosition::SideSurroundRight,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_SURROUND_LEFT as i32,
        ChannelPosition::TopSurroundLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_TOP_SURROUND_RIGHT as i32,
        ChannelPosition::TopSurroundRight,
    ),
    (
        sys::AVChannel::AV_CHAN_BINAURAL_LEFT as i32,
        ChannelPosition::BinauralLeft,
    ),
    (
        sys::AVChannel::AV_CHAN_BINAURAL_RIGHT as i32,
        ChannelPosition::BinauralRight,
    ),
];

/// The position of FFmpeg's `AVChannel` id `id`; [`ChannelPosition::Unknown`] for any id without a Koma position
/// (unused, unknown, ambisonic and the like).
fn channel_position(id: i32) -> ChannelPosition {
    lookup(&CHANNELS, id, ChannelPosition::Unknown)
}

/// The most channels read from a layout.
pub(crate) const MAX_CHANNELS: usize = 64;

/// How many channels to read from a layout that declares `count` (FFmpeg's `nb_channels`): at most
/// [`MAX_CHANNELS`], none for a negative count.
pub(crate) fn channels_to_read(count: i32) -> usize {
    usize::try_from(count).unwrap_or(0).min(MAX_CHANNELS)
}

/// The position of the channel at `index` in a layout of channel order `order` (`AVChannelOrder`). A native
/// layout lists the set bits of `mask` from the lowest; a custom layout gives `custom_id`, the raw
/// `AVChannelCustom.id` of that channel. Every other order has no positions.
pub(crate) fn position_at(
    order: u32,
    mask: u64,
    custom_id: Option<i32>,
    index: usize,
) -> ChannelPosition {
    if order == sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE as u32 {
        (0..u64::BITS)
            .filter(|bit| mask >> bit & 1 == 1)
            .nth(index)
            .and_then(|bit| i32::try_from(bit).ok())
            .map_or(ChannelPosition::Unknown, channel_position)
    } else if order == sys::AVChannelOrder::AV_CHANNEL_ORDER_CUSTOM as u32 {
        custom_id.map_or(ChannelPosition::Unknown, channel_position)
    } else {
        ChannelPosition::Unknown
    }
}

/// The positions of the first `count` channels (at most [`MAX_CHANNELS`]) of a layout: `order` is its
/// `AVChannelOrder`, `mask` its native bit mask and `ids` the `id` of each custom channel. A custom channel
/// beyond `ids` is `Unknown`.
pub(crate) fn channel_positions(
    order: u32,
    count: usize,
    mask: u64,
    ids: &[i32],
) -> Vec<ChannelPosition> {
    (0..count.min(MAX_CHANNELS))
        .map(|index| position_at(order, mask, ids.get(index).copied(), index))
        .collect()
}

/// Whether `bits` has a bit of `flag` set (an FFmpeg flag word tested against one flag).
pub(crate) fn has_flag(bits: i32, flag: i32) -> bool {
    bits & flag != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChannelPosition as P;

    const NATIVE: u32 = sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE as u32;
    const CUSTOM: u32 = sys::AVChannelOrder::AV_CHANNEL_ORDER_CUSTOM as u32;

    #[test]
    fn lookup_finds_a_row_or_falls_back() {
        assert_eq!(lookup(&[(1, 'a'), (2, 'b')], 2, 'z'), 'b');
        assert_eq!(lookup(&[(1, 'a'), (2, 'b')], 3, 'z'), 'z');
    }

    #[test]
    fn pixel_formats_map() {
        use sys::AVPixelFormat as F;
        let all = [
            (F::AV_PIX_FMT_YUV420P, PixelFormat::Yuv420p),
            (F::AV_PIX_FMT_YUV422P, PixelFormat::Yuv422p),
            (F::AV_PIX_FMT_YUV444P, PixelFormat::Yuv444p),
            (F::AV_PIX_FMT_YUV420P10LE, PixelFormat::Yuv420p10),
            (F::AV_PIX_FMT_YUV422P10LE, PixelFormat::Yuv422p10),
            (F::AV_PIX_FMT_YUV444P10LE, PixelFormat::Yuv444p10),
            (F::AV_PIX_FMT_YUV420P12LE, PixelFormat::Yuv420p12),
            (F::AV_PIX_FMT_YUV422P12LE, PixelFormat::Yuv422p12),
            (F::AV_PIX_FMT_YUV444P12LE, PixelFormat::Yuv444p12),
        ];
        for (raw, expected) in all {
            assert_eq!(pixel_format(raw as i32), expected);
        }
        assert_eq!(pixel_format(F::AV_PIX_FMT_RGB24 as i32), PixelFormat::Other);
        assert_eq!(pixel_format(-1), PixelFormat::Other);
    }

    #[test]
    fn sample_formats_map() {
        use SampleKind as K;
        use sys::AVSampleFormat as F;
        let all = [
            (F::AV_SAMPLE_FMT_U8, K::U8, false),
            (F::AV_SAMPLE_FMT_S16, K::S16, false),
            (F::AV_SAMPLE_FMT_S32, K::S32, false),
            (F::AV_SAMPLE_FMT_S64, K::S64, false),
            (F::AV_SAMPLE_FMT_FLT, K::F32, false),
            (F::AV_SAMPLE_FMT_DBL, K::F64, false),
            (F::AV_SAMPLE_FMT_U8P, K::U8, true),
            (F::AV_SAMPLE_FMT_S16P, K::S16, true),
            (F::AV_SAMPLE_FMT_S32P, K::S32, true),
            (F::AV_SAMPLE_FMT_S64P, K::S64, true),
            (F::AV_SAMPLE_FMT_FLTP, K::F32, true),
            (F::AV_SAMPLE_FMT_DBLP, K::F64, true),
        ];
        for (raw, kind, planar) in all {
            assert_eq!(
                sample_format(raw as i32),
                Some(SampleFormat { kind, planar })
            );
        }
        assert_eq!(sample_format(F::AV_SAMPLE_FMT_NONE as i32), None);
        assert_eq!(sample_format(F::AV_SAMPLE_FMT_DSD as i32), None);
        assert_eq!(sample_format(-1), None);
        let sizes = [K::U8, K::S16, K::S32, K::S64, K::F32, K::F64].map(SampleKind::bytes);
        assert_eq!(sizes, [1, 2, 4, 8, 4, 8]);
    }

    fn describe(matrix: u32, range: u32, primaries: u32, transfer: u32) -> ColourDescription {
        colour(RawColour {
            matrix,
            range,
            primaries,
            transfer,
            chroma: 0,
        })
    }

    #[test]
    fn chroma_locations_map() {
        use ChromaLocation as C;
        use sys::AVChromaLocation as L;
        let all = [
            (L::AVCHROMA_LOC_UNSPECIFIED, C::Unspecified),
            (L::AVCHROMA_LOC_LEFT, C::Left),
            (L::AVCHROMA_LOC_CENTER, C::Centre),
            (L::AVCHROMA_LOC_TOPLEFT, C::TopLeft),
            (L::AVCHROMA_LOC_TOP, C::Top),
            (L::AVCHROMA_LOC_BOTTOMLEFT, C::BottomLeft),
            (L::AVCHROMA_LOC_BOTTOM, C::Bottom),
        ];
        for (raw, expected) in all {
            assert_eq!(chroma_location(raw as u32), expected, "{raw:?}");
        }
        assert_eq!(chroma_location(L::AVCHROMA_LOC_NB as u32), C::Unspecified);
        assert_eq!(chroma_location(u32::MAX), C::Unspecified);
        let raw = RawColour {
            matrix: 0,
            range: 0,
            primaries: 0,
            transfer: 0,
            chroma: L::AVCHROMA_LOC_CENTER as u32,
        };
        assert_eq!(colour(raw).chroma, C::Centre);
    }

    const fn q(num: i32, den: i32) -> sys::AVRational {
        sys::AVRational { num, den }
    }

    /// The mastering display of `hdr10-meta.mkv` as FFmpeg's HEVC decoder stores it (x265's
    /// `G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1)`, in red, green, blue order).
    fn display() -> RawMastering {
        RawMastering {
            display_primaries: [
                [q(34_000, 50_000), q(16_000, 50_000)],
                [q(13_250, 50_000), q(34_500, 50_000)],
                [q(7_500, 50_000), q(3_000, 50_000)],
            ],
            white_point: [q(15_635, 50_000), q(16_450, 50_000)],
            min_luminance: q(1, 10_000),
            max_luminance: q(10_000_000, 10_000),
            has_primaries: 1,
            has_luminance: 1,
        }
    }

    const fn xy(x: f32, y: f32) -> Chromaticity {
        Chromaticity { x, y }
    }

    #[test]
    fn a_mastering_display_is_read() {
        assert_eq!(
            mastering(&display()),
            Some(MasteringDisplay {
                red: xy(0.68, 0.32),
                green: xy(0.265, 0.69),
                blue: xy(0.15, 0.06),
                white: xy(0.3127, 0.329),
                min_nits: 0.0001,
                max_nits: 1000.0,
            })
        );
    }

    #[test]
    fn a_mastering_peak_outside_50_to_10000_is_absent() {
        let cases = [
            (q(49, 1), false),
            (q(50, 1), true),
            (q(10_000, 1), true),
            (q(10_001, 1), false),
            (q(0, 1), false),
            (q(-1_000, 1), false),
            (q(490_000, 10_000), false),
            (q(500_000, 10_000), true),
            (q(100_000_000, 10_000), true),
            (q(100_010_000, 10_000), false),
        ];
        for (max_luminance, present) in cases {
            let raw = RawMastering {
                max_luminance,
                ..display()
            };
            assert_eq!(mastering(&raw).is_some(), present, "{max_luminance:?}");
        }
        let raw = RawMastering {
            max_luminance: q(50, 1),
            ..display()
        };
        assert_eq!(mastering(&raw).map(|m| m.max_nits), Some(50.0));
    }

    #[test]
    fn a_mastering_minimum_must_be_from_0_to_below_the_maximum() {
        let cases = [
            (q(1, 10_000), q(10_000_000, 10_000), true),
            (q(0, 1), q(1_000, 1), true),
            (q(-1, 10_000), q(1_000, 1), false),
            (q(1_000, 1), q(1_000, 1), false),
            (q(2_000, 2), q(1_000, 1), false),
            (q(1_100, 1), q(10_000_000, 10_000), false),
            (q(900, 1), q(10_000_000, 10_000), true),
            (q(9_000_000, 10_000), q(1_000, 1), true),
            (q(11_000_000, 10_000), q(1_000, 1), false),
        ];
        for (min_luminance, max_luminance, present) in cases {
            let raw = RawMastering {
                min_luminance,
                max_luminance,
                ..display()
            };
            assert_eq!(
                mastering(&raw).is_some(),
                present,
                "{min_luminance:?} {max_luminance:?}"
            );
        }
    }

    #[test]
    fn a_mastering_coordinate_outside_0_to_1_is_absent() {
        let coordinates: [fn(&mut RawMastering) -> &mut sys::AVRational; 8] = [
            |m| &mut m.display_primaries[0][0],
            |m| &mut m.display_primaries[0][1],
            |m| &mut m.display_primaries[1][0],
            |m| &mut m.display_primaries[1][1],
            |m| &mut m.display_primaries[2][0],
            |m| &mut m.display_primaries[2][1],
            |m| &mut m.white_point[0],
            |m| &mut m.white_point[1],
        ];
        for (index, coordinate) in coordinates.into_iter().enumerate() {
            for (value, present) in [
                (q(-1, 50_000), false),
                (q(50_001, 50_000), false),
                (q(2, 1), false),
                (q(0, 1), true),
                (q(50_000, 50_000), true),
            ] {
                let mut raw = display();
                *coordinate(&mut raw) = value;
                assert_eq!(
                    mastering(&raw).is_some(),
                    present,
                    "coordinate {index}, {value:?}"
                );
            }
        }
    }

    #[test]
    fn a_mastering_display_without_a_part_is_absent() {
        let no_primaries = RawMastering {
            has_primaries: 0,
            ..display()
        };
        let no_luminance = RawMastering {
            has_luminance: 0,
            ..display()
        };
        assert_eq!(mastering(&no_primaries), None);
        assert_eq!(mastering(&no_luminance), None);
    }

    #[test]
    fn a_mastering_display_with_a_bad_denominator_is_absent() {
        let parts: [fn(&mut RawMastering) -> &mut sys::AVRational; 10] = [
            |m| &mut m.display_primaries[0][0],
            |m| &mut m.display_primaries[0][1],
            |m| &mut m.display_primaries[1][0],
            |m| &mut m.display_primaries[1][1],
            |m| &mut m.display_primaries[2][0],
            |m| &mut m.display_primaries[2][1],
            |m| &mut m.white_point[0],
            |m| &mut m.white_point[1],
            |m| &mut m.min_luminance,
            |m| &mut m.max_luminance,
        ];
        for (index, part) in parts.into_iter().enumerate() {
            for den in [0, -1] {
                let mut raw = display();
                part(&mut raw).den = den;
                assert_eq!(mastering(&raw), None, "rational {index}, denominator {den}");
                *part(&mut raw) = q(0, den);
                assert_eq!(mastering(&raw), None, "rational {index}, 0 / {den}");
            }
        }
        let mut zero = display();
        zero.max_luminance = q(0, 0);
        assert_eq!(mastering(&zero), None);
    }

    fn light(max_cll: u32, max_fall: u32) -> RawContentLight {
        RawContentLight { max_cll, max_fall }
    }

    #[test]
    fn a_content_light_level_is_read() {
        assert_eq!(
            content_light(light(1000, 400)),
            Some(ContentLight {
                max_cll: 1000,
                max_fall: 400
            })
        );
        assert_eq!(
            content_light(light(50, 0)),
            Some(ContentLight {
                max_cll: 50,
                max_fall: 0
            })
        );
        assert_eq!(
            content_light(light(10_000, 10_000)).map(|c| c.max_cll),
            Some(10_000)
        );
    }

    #[test]
    fn a_max_cll_of_0_or_above_10000_is_absent() {
        for max_cll in [0, 49, 10_001, 65_535, 65_536, u32::MAX] {
            assert_eq!(content_light(light(max_cll, 400)), None, "MaxCLL {max_cll}");
        }
    }

    #[test]
    fn a_max_fall_too_large_for_16_bits_is_absent() {
        assert_eq!(content_light(light(1000, 65_536)), None);
        assert_eq!(
            content_light(light(1000, 65_535)).map(|c| c.max_fall),
            Some(65_535)
        );
    }

    #[test]
    fn hdr_metadata_keeps_the_valid_parts() {
        assert_eq!(hdr(None, None), HdrMetadata::default());
        let both = hdr(Some(display()), Some(light(1000, 400)));
        assert_eq!(both.mastering, mastering(&display()));
        assert_eq!(
            both.content_light,
            Some(ContentLight {
                max_cll: 1000,
                max_fall: 400
            })
        );
        let bad_light = hdr(Some(display()), Some(light(0, 0)));
        assert_eq!(
            (bad_light.mastering.is_some(), bad_light.content_light),
            (true, None)
        );
        let bad_display = RawMastering {
            has_luminance: 0,
            ..display()
        };
        let only_light = hdr(Some(bad_display), Some(light(1000, 400)));
        assert_eq!(
            (only_light.mastering, only_light.content_light.is_some()),
            (None, true)
        );
    }

    #[test]
    fn colours_map() {
        use ColourMatrix as M;
        use ColourPrimaries as Pr;
        use ColourRange as R;
        use ColourTransfer as T;
        let d = |matrix, range, primaries, transfer| ColourDescription {
            matrix,
            range,
            primaries,
            transfer,
            chroma: ChromaLocation::Unspecified,
        };
        assert_eq!(
            describe(1, 1, 1, 1),
            d(M::Bt709, R::Limited, Pr::Bt709, T::Bt709)
        );
        assert_eq!(
            describe(9, 1, 9, 16),
            d(M::Bt2020Ncl, R::Limited, Pr::Bt2020, T::Pq)
        );
        assert_eq!(
            describe(0, 2, 2, 13),
            d(M::Identity, R::Full, Pr::Unspecified, T::Srgb)
        );
        assert_eq!(
            describe(6, 0, 6, 18),
            d(M::Bt601, R::Unspecified, Pr::Bt601Ntsc, T::Hlg)
        );
        assert_eq!(
            describe(200, 7, 200, 200),
            d(M::Other, R::Unspecified, Pr::Other, T::Other)
        );
    }

    #[test]
    fn every_colour_row_maps() {
        let matrices = [
            (0, ColourMatrix::Identity),
            (1, ColourMatrix::Bt709),
            (2, ColourMatrix::Unspecified),
            (5, ColourMatrix::Bt601),
            (6, ColourMatrix::Bt601),
            (9, ColourMatrix::Bt2020Ncl),
            (10, ColourMatrix::Bt2020Cl),
            (14, ColourMatrix::ICtCp),
            (4, ColourMatrix::Other),
        ];
        for (raw, expected) in matrices {
            assert_eq!(describe(raw, 0, 0, 0).matrix, expected, "matrix {raw}");
        }
        let primaries = [
            (1, ColourPrimaries::Bt709),
            (2, ColourPrimaries::Unspecified),
            (5, ColourPrimaries::Bt601Pal),
            (6, ColourPrimaries::Bt601Ntsc),
            (7, ColourPrimaries::Bt601Ntsc),
            (9, ColourPrimaries::Bt2020),
            (11, ColourPrimaries::DciP3),
            (12, ColourPrimaries::DisplayP3),
            (8, ColourPrimaries::Other),
        ];
        for (raw, expected) in primaries {
            assert_eq!(
                describe(0, 0, raw, 0).primaries,
                expected,
                "primaries {raw}"
            );
        }
        let transfers = [
            (1, ColourTransfer::Bt709),
            (2, ColourTransfer::Unspecified),
            (6, ColourTransfer::Bt709),
            (8, ColourTransfer::Linear),
            (13, ColourTransfer::Srgb),
            (14, ColourTransfer::Bt709),
            (15, ColourTransfer::Bt709),
            (16, ColourTransfer::Pq),
            (18, ColourTransfer::Hlg),
            (9, ColourTransfer::Other),
        ];
        for (raw, expected) in transfers {
            assert_eq!(describe(0, 0, 0, raw).transfer, expected, "transfer {raw}");
        }
        let ranges = [
            (0, ColourRange::Unspecified),
            (1, ColourRange::Limited),
            (2, ColourRange::Full),
            (3, ColourRange::Unspecified),
        ];
        for (raw, expected) in ranges {
            assert_eq!(describe(0, raw, 0, 0).range, expected, "range {raw}");
        }
    }

    #[test]
    fn native_layouts_give_positions() {
        let all: Vec<_> = (0..6)
            .map(|i| position_at(NATIVE, 0x60F, None, i))
            .collect();
        assert_eq!(
            all,
            [
                P::FrontLeft,
                P::FrontRight,
                P::FrontCentre,
                P::LowFrequency,
                P::SideLeft,
                P::SideRight
            ]
        );
        assert_eq!(
            channel_positions(NATIVE, 6, 0x60F, &[]),
            [
                P::FrontLeft,
                P::FrontRight,
                P::FrontCentre,
                P::LowFrequency,
                P::SideLeft,
                P::SideRight
            ]
        );
        for (bit, position) in [
            (15, P::TopBackLeft),
            (35, P::LowFrequency2),
            (41, P::SideSurroundLeft),
            (44, P::TopSurroundRight),
        ] {
            assert_eq!(
                position_at(NATIVE, 1 << bit, None, 0),
                position,
                "bit {bit}"
            );
        }
        assert_eq!(position_at(NATIVE, 0x3, None, 2), P::Unknown);
        assert_eq!(position_at(NATIVE, 1 << 29, None, 0), P::StereoLeft);
        assert_eq!(position_at(NATIVE, 1 << 61, None, 0), P::BinauralLeft);
        assert_eq!(position_at(NATIVE, 1 << 62, None, 0), P::BinauralRight);
        assert_eq!(position_at(NATIVE, 1 << 63, None, 0), P::Unknown);
        assert_eq!(position_at(NATIVE, 1 << 20, None, 0), P::Unknown);
        assert_eq!(position_at(NATIVE, 0b110, Some(0), 0), P::FrontRight);
        assert_eq!(position_at(NATIVE, 0b110, None, 1), P::FrontCentre);
    }

    #[test]
    fn every_native_position_maps() {
        let expected: Vec<(u32, P)> = CHANNELS
            .iter()
            .map(|(id, p)| (u32::try_from(*id).unwrap(), *p))
            .collect();
        assert_eq!(expected.len(), 36);
        for (bit, position) in expected {
            assert_eq!(
                position_at(NATIVE, 1 << bit, None, 0),
                position,
                "bit {bit}"
            );
        }
    }

    #[test]
    fn custom_layouts_map_each_channel() {
        assert_eq!(
            channel_positions(CUSTOM, 2, 0, &[1, 0]),
            [P::FrontRight, P::FrontLeft]
        );
        assert_eq!(
            channel_positions(CUSTOM, 2, 0, &[61, 62]),
            [P::BinauralLeft, P::BinauralRight]
        );
        assert_eq!(
            channel_positions(CUSTOM, 3, 0, &[1024, -1, 999]),
            [P::Unknown; 3]
        );
        assert_eq!(
            channel_positions(CUSTOM, 3, 0, &[0]),
            [P::FrontLeft, P::Unknown, P::Unknown]
        );
    }

    #[test]
    fn positions_stop_at_64() {
        assert_eq!(
            channel_positions(CUSTOM, 100, 0, &[0; 100]).len(),
            MAX_CHANNELS
        );
        assert_eq!(channel_positions(CUSTOM, 64, 0, &[0; 100]).len(), 64);
        assert_eq!(channel_positions(CUSTOM, 63, 0, &[0; 100]).len(), 63);
        assert!(channel_positions(CUSTOM, 0, 0, &[0]).is_empty());
    }

    #[test]
    fn at_most_64_channel_ids_are_read() {
        assert_eq!(channels_to_read(2), 2);
        assert_eq!(channels_to_read(64), 64);
        assert_eq!(channels_to_read(65), 64);
        assert_eq!(channels_to_read(0), 0);
        assert_eq!(channels_to_read(-1), 0);
    }

    #[test]
    fn other_orders_are_unknown() {
        for order in [
            sys::AVChannelOrder::AV_CHANNEL_ORDER_UNSPEC as u32,
            sys::AVChannelOrder::AV_CHANNEL_ORDER_AMBISONIC as u32,
        ] {
            assert_eq!(channel_positions(order, 2, 0x3, &[0, 1]), [P::Unknown; 2]);
        }
    }

    #[test]
    fn flags_are_tested_bit_by_bit() {
        assert!(has_flag(64 | 1024, 64));
        assert!(!has_flag(64, 128));
        assert!(!has_flag(0, 64));
    }
}
