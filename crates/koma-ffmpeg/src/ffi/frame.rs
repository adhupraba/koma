//! Decoded frames: one `AVFrame` each, allocated once and refilled by a decoder.

use std::ffi::c_int;
use std::ptr::{self, NonNull};
use std::slice;

use ffmpeg_sys_next as sys;
use koma_core::{
    ChannelPosition, ColourDescription, HdrMetadata, MediaTime, PixelFormat, TimeBase,
};

use crate::FfmpegError;
use crate::ffi::read_u32;
use crate::formats::{
    RawColour, RawContentLight, RawMastering, SampleFormat, colour, has_flag, hdr, pixel_format,
    position_at, sample_format,
};
use crate::guard::non_null;
use crate::live;
use crate::samples::{audio_plane_len, audio_planes, write_interleaved};
use crate::time::{media_duration, media_time};

const NATIVE: u32 = sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE as u32;
const CUSTOM: u32 = sys::AVChannelOrder::AV_CHANNEL_ORDER_CUSTOM as u32;

/// One `AVFrame` and the time base of the decoder that last filled it: the part every kind of decoded frame shares.
pub(crate) struct Frame {
    frame: NonNull<sys::AVFrame>,
    /// The decoder's `pkt_timebase`, set when a frame is received: `best_effort_timestamp` is in it.
    time_base: Option<TimeBase>,
}

// SAFETY: a `Frame` owns its `AVFrame`, and nothing else holds the pointer. The picture or sample buffers it refers to
// are reference-counted with atomic counts, and a decoder's buffer pool takes them back under its own lock
// (`AVBufferPool`, `libavutil/buffer.c`, FFmpeg 9.1), so the frame can be read and released on another thread while
// the decoder runs on. `Frame` stays `!Sync` (its raw pointer makes it so, and nothing implements `Sync`): nothing
// needs to share one.
unsafe impl Send for Frame {}

impl Frame {
    /// An empty frame.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when the allocation fails.
    pub(crate) fn new() -> Result<Frame, FfmpegError> {
        // SAFETY: the function takes no arguments and returns a blank frame or null.
        non_null(unsafe { sys::av_frame_alloc() }).map(|frame| {
            live::opened();
            Frame {
                frame,
                time_base: None,
            }
        })
    }

    /// The frame, for `avcodec_receive_frame`.
    pub(crate) fn as_mut_ptr(&mut self) -> *mut sys::AVFrame {
        self.frame.as_ptr()
    }

    /// Records the time base of the decoder filling the frame.
    pub(crate) fn set_time_base(&mut self, time_base: Option<TimeBase>) {
        self.time_base = time_base;
    }

    /// The presentation time FFmpeg estimates (`best_effort_timestamp`), or `None` when it has none.
    pub(crate) fn pts(&self) -> Option<MediaTime> {
        media_time(self.raw().best_effort_timestamp, self.time_base)
    }

    /// How long FFmpeg says the frame lasts (`duration`), or `None` when that is unknown.
    pub(crate) fn duration(&self) -> Option<MediaTime> {
        media_duration(self.raw().duration, self.time_base)
    }

    /// The frame's colour codes, read as plain numbers: they come from the file unchecked (Matroska passes them
    /// through), so reading them as `ffmpeg-sys-next` enums could be undefined behaviour.
    pub(crate) fn raw_colour(&self) -> RawColour {
        let frame = self.frame.as_ptr();
        // SAFETY: the frame is live while `self` is, and each field is a 32-bit C enum.
        unsafe {
            RawColour {
                matrix: read_u32(ptr::addr_of!((*frame).colorspace)),
                range: read_u32(ptr::addr_of!((*frame).color_range)),
                primaries: read_u32(ptr::addr_of!((*frame).color_primaries)),
                transfer: read_u32(ptr::addr_of!((*frame).color_trc)),
                chroma: read_u32(ptr::addr_of!((*frame).chroma_location)),
            }
        }
    }

    /// The payload of the frame's side data of type `kind`, or `None` when the frame has none. Only the entry's `data`
    /// and `size` are read, as plain fields.
    fn side_data(&self, kind: sys::AVFrameSideDataType) -> Option<&[u8]> {
        // SAFETY: the frame is live while `self` is; the function only searches its side-data list.
        let entry = unsafe { sys::av_frame_get_side_data(self.frame.as_ptr(), kind) };
        NonNull::new(entry)
            .and_then(|entry| {
                // SAFETY: an entry of the frame's list stays live while the frame holds it.
                let (data, size) = unsafe {
                    (
                        ptr::addr_of!((*entry.as_ptr()).data).read(),
                        ptr::addr_of!((*entry.as_ptr()).size).read(),
                    )
                };
                NonNull::new(data).map(|data| (data, size))
            })
            .map(|(data, size)| {
                // SAFETY: `data` holds `size` bytes, which the frame keeps and FFmpeg does not write while it holds
                // them; refilling the frame needs `&mut self`, so the slice cannot outlive them.
                unsafe { slice::from_raw_parts(data.as_ptr(), size) }
            })
    }

    /// The payload of the frame's side data of type `kind` read as a `T`; `None` when the frame has none or it is
    /// shorter than a `T`.
    fn payload<T: Plain>(&self, kind: sys::AVFrameSideDataType) -> Option<T> {
        self.side_data(kind).and_then(read_plain)
    }

    /// The start address and size of each buffer that holds the frame's data (`AVFrame.buf`, then `extended_buf`,
    /// which holds the buffers of an audio frame's planes past the eighth). FFmpeg documents that every `data` and
    /// `extended_data` pointer of a frame points inside one of them (`libavutil/frame.h`, lines 645 to 654, FFmpeg
    /// 9.1).
    fn buffers(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let raw = self.raw();
        let extended = NonNull::new(raw.extended_buf)
            .zip(usize::try_from(raw.nb_extended_buf).ok())
            .map_or(&[][..], |(list, count)| {
                // SAFETY: `extended_buf` holds `nb_extended_buf` buffer references while the frame holds them.
                unsafe { slice::from_raw_parts(list.as_ptr().cast_const(), count) }
            });
        raw.buf
            .iter()
            .chain(extended)
            .filter_map(|&buffer| NonNull::new(buffer))
            .map(|buffer| {
                // SAFETY: a buffer reference of the frame stays live while the frame holds it, which ends only when a
                // decoder refills the frame (`&mut self`) or the frame drops.
                let buffer = unsafe { buffer.as_ref() };
                (buffer.data.addr(), buffer.size)
            })
    }

    /// The position of channel `index` in the frame's channel layout (`formats::position_at`). The order and a custom
    /// channel's id are read as plain numbers, never as the bindings' enums (FFI rule 1): the file can give any value.
    /// A custom channel's id is read only for an `index` below `nb_channels`, the length of the layout's map.
    fn channel_position(&self, index: usize) -> ChannelPosition {
        let frame = self.frame.as_ptr();
        // SAFETY: the frame is live while `self` is; `order` is a 32-bit C enum; the union holds the mask for a native
        // order and, for a custom one, the map: null or `nb_channels` entries, each with a 32-bit C enum `id`.
        unsafe {
            let layout = ptr::addr_of!((*frame).ch_layout);
            let order = read_u32(ptr::addr_of!((*layout).order));
            let mask = if order == NATIVE { (*layout).u.mask } else { 0 };
            let map = if order == CUSTOM {
                (*layout).u.map
            } else {
                ptr::null_mut()
            };
            let id = NonNull::new(map)
                .zip(usize::try_from((*layout).nb_channels).ok())
                .filter(|&(_, count)| (0..count).contains(&index))
                .map(|(map, _)| {
                    read_u32(ptr::addr_of!((*map.as_ptr().add(index)).id)).cast_signed()
                });
            position_at(order, mask, id, index)
        }
    }

    /// The frame's fields. Read only integer and pointer fields through it: its enum fields (`colorspace`,
    /// `color_range`, `color_primaries`, `color_trc`, `chroma_location` and the like) can hold any value the file
    /// gave, so read those raw from the pointer, as [`Frame::raw_colour`] does (FFI rule 1).
    pub(crate) fn raw(&self) -> &sys::AVFrame {
        // SAFETY: the frame is live while `self` is; FFmpeg writes it only when a decoder fills it, which takes
        // `&mut self`.
        unsafe { self.frame.as_ref() }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let mut frame = self.frame.as_ptr();
        // SAFETY: the frame came from `av_frame_alloc` and nothing else holds it; `av_frame_free` releases its buffers,
        // then frees it.
        unsafe { sys::av_frame_free(&raw mut frame) };
        live::closed();
    }
}

/// One decoded picture, filled by [`VideoDecoder::receive_frame`](crate::VideoDecoder::receive_frame). A frame is
/// allocated once and reused: receiving into it releases the picture it held, which returns its buffers to the
/// decoder's pool, so decoding allocates nothing in Koma's code. Its times are in the file's time.
///
/// A `VideoFrame` can move to another thread but cannot be shared between threads.
pub struct VideoFrame {
    /// Lazily allocated reusable `DRM_PRIME` mapping for VA-API frames; declared before `frame` so
    /// mapped DRM file descriptors close before the underlying VA-API surface returns to its pool.
    pub(super) drm_map: Option<Frame>,
    pub(super) frame: Frame,
    /// Process-wide identifier of the hardware frame pool that produced this picture (0 for software).
    pub(super) pool_id: u64,
    /// Marks a test-only fake hardware surface (enabled by the `fakes` feature).
    #[cfg(feature = "fakes")]
    pub(super) fake_hw: bool,
}

impl VideoFrame {
    /// An empty frame, for [`VideoDecoder::receive_frame`](crate::VideoDecoder::receive_frame) to fill.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when the allocation fails.
    pub fn new() -> Result<VideoFrame, FfmpegError> {
        Frame::new().map(|frame| VideoFrame {
            drm_map: None,
            frame,
            pool_id: 0,
            #[cfg(feature = "fakes")]
            fake_hw: false,
        })
    }

    /// The width in pixels; 0 for an empty frame.
    #[must_use]
    pub fn width(&self) -> u32 {
        u32::try_from(self.frame.raw().width).unwrap_or(0)
    }

    /// The height in pixels; 0 for an empty frame.
    #[must_use]
    pub fn height(&self) -> u32 {
        u32::try_from(self.frame.raw().height).unwrap_or(0)
    }

    /// The presentation time FFmpeg estimates (its best-effort timestamp), or `None` when it has none.
    #[must_use]
    pub fn pts(&self) -> Option<MediaTime> {
        self.frame.pts()
    }

    /// Whether the picture is a keyframe (`AV_FRAME_FLAG_KEY`).
    #[must_use]
    pub fn is_keyframe(&self) -> bool {
        has_flag(self.frame.raw().flags, sys::AV_FRAME_FLAG_KEY)
    }

    /// How long the picture lasts, or `None` when that is unknown.
    #[must_use]
    pub fn duration(&self) -> Option<MediaTime> {
        self.frame.duration()
    }

    /// The pixel format; [`PixelFormat::Other`] for a format Koma does not upload (its FFmpeg value is
    /// [`raw_pixel_format`](VideoFrame::raw_pixel_format)) and for an empty frame.
    #[must_use]
    pub fn pixel_format(&self) -> PixelFormat {
        pixel_format(self.raw_pixel_format())
    }

    /// FFmpeg's `AVPixelFormat` value of the picture, for diagnostics; -1 (`AV_PIX_FMT_NONE`) for an empty frame.
    #[must_use]
    pub fn raw_pixel_format(&self) -> i32 {
        self.frame.raw().format
    }

    /// Plane `index` of the picture (0 luma, 1 and 2 chroma): [`PixelFormat::plane_rows`] of the height rows, one
    /// stride apart, up to the last visible byte of the last row. `None` for a [`PixelFormat::Other`] picture, a plane the format
    /// does not have or the frame does not hold, a negative stride (a picture stored bottom up), and a plane whose last
    /// row would end past the frame's buffer.
    #[must_use]
    pub fn plane(&self, index: usize) -> Option<Plane<'_>> {
        let raw = self.frame.raw();
        let format = self.pixel_format();
        format
            .plane_rows(index, self.height())
            .zip(format.plane_row_bytes(index, self.width()))
            .zip(raw.linesize.get(index).copied())
            .and_then(|((rows, row), stride)| plane_size(stride, rows, row))
            .zip(raw.data.get(index).copied().and_then(NonNull::new))
            .filter(|&((_, len), data)| {
                self.frame
                    .buffers()
                    .any(|(start, size)| fits(data.addr().get(), len, start, size))
            })
            .map(|((stride, len), data)| Plane {
                // SAFETY: the `len` bytes from `data` lie inside one of the frame's buffers (just checked), which
                // FFmpeg keeps alive and does not write while the frame holds it; receiving into the frame needs
                // `&mut self`, so the slice cannot outlive the picture.
                data: unsafe { slice::from_raw_parts(data.as_ptr(), len) },
                stride,
            })
    }

    /// The colour description: matrix, range, primaries, transfer and chroma siting, as the decoder set them on the
    /// picture.
    #[must_use]
    pub fn colour(&self) -> ColourDescription {
        colour(self.frame.raw_colour())
    }

    /// The HDR static metadata the decoder attached to the picture: the mastering display
    /// (`AV_FRAME_DATA_MASTERING_DISPLAY_METADATA`) and the content light level (`AV_FRAME_DATA_CONTENT_LIGHT_LEVEL`).
    /// Each part is `None` when the picture lacks it or its values are out of range. The mastering display is absent
    /// when it lacks its primaries or its luminances, a denominator is not positive, a primary or white-point
    /// coordinate is outside 0 to 1, its maximum is outside 50 to 10 000 cd/m², or its minimum is negative or not below
    /// the maximum. The content light level is absent when `MaxCLL` is outside 50 to 10 000 cd/m² (0 included) or
    /// `MaxFALL` does not fit in 16 bits. Reading allocates nothing.
    #[must_use]
    pub fn hdr(&self) -> HdrMetadata {
        use sys::AVFrameSideDataType as Kind;
        hdr(
            self.frame
                .payload(Kind::AV_FRAME_DATA_MASTERING_DISPLAY_METADATA),
            self.frame.payload(Kind::AV_FRAME_DATA_CONTENT_LIGHT_LEVEL),
        )
    }

    /// The frame, for the decoder to fill.
    pub(crate) fn frame_mut(&mut self) -> &mut Frame {
        &mut self.frame
    }
}

/// A C struct that side data carries, made only of integers, so that any bytes of its size are a valid value.
///
/// # Safety
/// The type is `#[repr(C)]`, `Copy` and has only integer fields (no padding, no enum, no pointer).
unsafe trait Plain: Copy {}

// SAFETY: `#[repr(C)]`, ten `AVRational`s (two `c_int`s each) and two `c_int`s.
unsafe impl Plain for RawMastering {}

// SAFETY: `#[repr(C)]`, two `c_uint`s.
unsafe impl Plain for RawContentLight {}

/// The first `size_of::<T>()` bytes of `bytes` as a `T`, or `None` when `bytes` is shorter.
fn read_plain<T: Plain>(bytes: &[u8]) -> Option<T> {
    bytes.get(..size_of::<T>()).map(|bytes| {
        // SAFETY: `bytes` holds `size_of::<T>()` readable bytes, any bytes are a valid `T` (`Plain`), and
        // `read_unaligned` needs no alignment.
        unsafe { bytes.as_ptr().cast::<T>().read_unaligned() }
    })
}

/// One block of decoded audio, filled by [`AudioDecoder::receive_frame`](crate::AudioDecoder::receive_frame). A frame is
/// allocated once and reused: receiving into it releases the samples it held, which returns their buffers to the
/// decoder's pool, so decoding allocates nothing in Koma's code. Its times are in the file's time.
///
/// An `AudioFrame` can move to another thread but cannot be shared between threads.
pub struct AudioFrame {
    frame: Frame,
}

impl AudioFrame {
    /// An empty frame, for [`AudioDecoder::receive_frame`](crate::AudioDecoder::receive_frame) to fill.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when the allocation fails.
    pub fn new() -> Result<AudioFrame, FfmpegError> {
        Frame::new().map(|frame| AudioFrame { frame })
    }

    /// The format of the samples; `None` for an empty frame and for a format that is not PCM.
    #[must_use]
    pub fn sample_format(&self) -> Option<SampleFormat> {
        sample_format(self.frame.raw().format)
    }

    /// The sample rate in hertz; 0 for an empty frame.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        u32::try_from(self.frame.raw().sample_rate).unwrap_or(0)
    }

    /// The number of channels; 0 for an empty frame.
    #[must_use]
    pub fn channel_count(&self) -> usize {
        usize::try_from(self.frame.raw().ch_layout.nb_channels).unwrap_or(0)
    }

    /// The speaker position of channel `index`; [`ChannelPosition::Unknown`] for a channel the layout does not place
    /// (an unspecified or ambisonic order, an unknown id) and for an index past the last channel.
    #[must_use]
    pub fn channel_position(&self, index: usize) -> ChannelPosition {
        self.frame.channel_position(index)
    }

    /// The number of samples in each channel; 0 for an empty frame.
    #[must_use]
    pub fn sample_count(&self) -> usize {
        usize::try_from(self.frame.raw().nb_samples).unwrap_or(0)
    }

    /// The bytes of plane `index`: for a planar format, channel `index`'s samples; for a packed one, plane 0 holds
    /// every channel's samples, alternating. Samples are in native byte order. `None` for an empty frame, a plane
    /// the frame does not have, and a plane that would end past the frame's buffers.
    #[must_use]
    pub fn plane(&self, index: usize) -> Option<&[u8]> {
        let raw = self.frame.raw();
        let channels = self.channel_count();
        self.sample_format()
            .zip(NonNull::new(raw.extended_data))
            .and_then(|(format, planes)| {
                // SAFETY: a frame with a sample format has one `extended_data` pointer per plane: one per channel for a
                // planar format, else one (`libavutil/frame.h`, lines 525 to 540, FFmpeg 9.1). The pointers stay while
                // the frame holds its samples.
                let planes = unsafe {
                    slice::from_raw_parts(
                        planes.as_ptr().cast_const(),
                        audio_planes(format, channels),
                    )
                };
                planes
                    .get(index)
                    .copied()
                    .and_then(NonNull::new)
                    .map(|data| (data, audio_plane_len(format, channels, self.sample_count())))
            })
            .filter(|&(data, len)| {
                self.frame
                    .buffers()
                    .any(|(start, size)| fits(data.addr().get(), len, start, size))
            })
            .map(|(data, len)| {
                // SAFETY: the `len` bytes from `data` lie inside one of the frame's buffers (just checked), which
                // FFmpeg keeps alive and does not write while the frame holds it; receiving into the frame needs
                // `&mut self`, so the slice cannot outlive the samples.
                unsafe { slice::from_raw_parts(data.as_ptr(), len) }
            })
    }

    /// The presentation time FFmpeg estimates (its best-effort timestamp), or `None` when it has none. When the
    /// container records the stream's codec delay (Matroska's `CodecDelay`, Ogg Opus's pre-skip, an MP4 edit list),
    /// FFmpeg drops those leading samples and the first frame starts where the stream does; otherwise (AAC in
    /// MPEG-TS, for one) the first frames keep the priming samples and start before it.
    #[must_use]
    pub fn pts(&self) -> Option<MediaTime> {
        self.frame.pts()
    }

    /// Converts the samples to 32-bit floats, channels interleaved, into `out`: as many whole sample frames (one sample
    /// of every channel) as both the frame and `out` hold, that is the sample count or `out.len()` / the channel count,
    /// whichever is smaller. Integer samples are scaled to -1.0..1.0. Returns the number of floats written (sample frames
    /// × channels): 0 for an empty frame, a frame without channels or a plane [`plane`](AudioFrame::plane) does not
    /// give. Every plane is checked before anything is written, so `out` is left alone when 0 is returned, and so is
    /// the rest of `out` otherwise.
    pub fn copy_to_f32_interleaved(&self, out: &mut [f32]) -> usize {
        let channels = self.channel_count();
        self.sample_format()
            .zip(out.len().checked_div(channels))
            .filter(|&(format, _)| {
                (0..audio_planes(format, channels)).all(|index| self.plane(index).is_some())
            })
            .map_or(0, |(format, frames)| {
                let out = &mut out[..frames.min(self.sample_count()) * channels];
                let planes = audio_planes(format, channels);
                (0..planes)
                    .filter_map(|index| {
                        self.plane(index)
                            .map(|plane| write_interleaved(format.kind, plane, index, planes, out))
                    })
                    .sum()
            })
    }

    /// The frame, for the decoder to fill.
    pub(crate) fn frame_mut(&mut self) -> &mut Frame {
        &mut self.frame
    }
}

/// One plane of a picture. Its rows start `stride` bytes apart, and the picture uses the first
/// [`PixelFormat::plane_row_bytes`] of each; the rest is padding. The last row has none, because cropping can leave the
/// buffer without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plane<'a> {
    /// The plane's bytes: `stride` × (rows − 1) + the visible bytes of a row.
    pub data: &'a [u8],
    /// The distance in bytes from the start of one row to the start of the next.
    pub stride: usize,
}

/// The stride and length in bytes of a plane of `rows` rows with `row` visible bytes each, which FFmpeg gives with
/// `linesize` `stride`; `None` for a negative stride (bottom-up storage) and without rows.
fn plane_size(stride: c_int, rows: u32, row: usize) -> Option<(usize, usize)> {
    let stride = usize::try_from(stride).ok()?;
    let before_last = rows.checked_sub(1)? as usize;
    // A length that does not fit in memory fits in no buffer either.
    Some((
        stride,
        stride.saturating_mul(before_last).saturating_add(row),
    ))
}

/// Whether `len` bytes from address `start` lie inside the buffer of `size` bytes at address `buffer`.
fn fits(start: usize, len: usize, buffer: usize, size: usize) -> bool {
    start
        .checked_sub(buffer)
        .is_some_and(|offset| offset < size && len <= size - offset)
}

#[cfg(test)]
mod tests {
    use koma_core::{
        ChannelPosition as P, ChromaLocation, Chromaticity, ColourMatrix, ColourPrimaries,
        ColourRange, ColourTransfer, ContentLight, MasteringDisplay,
    };

    use super::*;
    use crate::test_media::{
        AV1_FLAC_MKV, CHANNELS_FR_FL_MOV, CHROMA_CENTRE_MKV, H264_AAC_MP4, HDR10_META_MKV,
        HEVC10_FEATURES_MKV, HLG_MKV, MAX_FRAMES, MAX_PACKETS, OPUS_OGG, SD601_MP4,
        SINE_1000_500_S16LE_RAW, SQUARE_DSF, memory,
    };
    use crate::{
        AudioDecoder, Demuxer, Packet, ReceiveOutcome, SampleFormat, SampleKind, SendOutcome,
        VideoDecoder,
    };

    #[test]
    fn an_empty_frame_holds_nothing() {
        let frame = VideoFrame::new().unwrap();
        assert_eq!((frame.width(), frame.height()), (0, 0));
        assert_eq!((frame.pts(), frame.duration()), (None, None));
        assert!(!frame.is_keyframe());
        assert_eq!(
            (frame.pixel_format(), frame.raw_pixel_format()),
            (
                PixelFormat::Other,
                sys::AVPixelFormat::AV_PIX_FMT_NONE as i32
            )
        );
        assert!(frame.plane(0).is_none());
        assert!(frame.hw_surface().is_none());
        assert_eq!(frame.colour(), ColourDescription::default());
        assert_eq!(frame.hdr(), HdrMetadata::default());
    }

    /// Decodes every picture of the video stream `stream` of `clip`, calling `check` on each; returns how many there
    /// were. Fails after [`MAX_PACKETS`] packets or [`MAX_FRAMES`] frames without the end.
    fn each_picture(clip: &[u8], stream: usize, mut check: impl FnMut(&VideoFrame)) -> usize {
        crate::init().unwrap();
        let (source, interrupt) = memory(clip);
        let mut demuxer = Demuxer::open(source, interrupt).unwrap();
        demuxer.set_active_streams(&[stream]);
        let mut decoder = VideoDecoder::open(&demuxer, stream, None).unwrap();
        let mut packet = Packet::new().unwrap();
        let mut frame = VideoFrame::new().unwrap();
        let mut count = 0;
        let mut receive = |decoder: &mut VideoDecoder| loop {
            match decoder.receive_frame(&mut frame).unwrap() {
                ReceiveOutcome::Frame => {
                    check(&frame);
                    count += 1;
                    assert!(count <= MAX_FRAMES, "over {MAX_FRAMES} frames");
                }
                outcome => break outcome,
            }
        };
        let mut packets = 0;
        while demuxer.read_packet(&mut packet).unwrap() {
            packets += 1;
            assert!(
                packets <= MAX_PACKETS,
                "no end within {MAX_PACKETS} packets"
            );
            assert_eq!(decoder.send_packet(&packet), Ok(SendOutcome::Accepted));
            assert_eq!(receive(&mut decoder), ReceiveOutcome::NeedsInput);
        }
        decoder.send_end_of_stream().unwrap();
        assert_eq!(receive(&mut decoder), ReceiveOutcome::EndOfStream);
        count
    }

    /// A rectangle of the test pattern (in luma samples) and the colour it shows: 8-bit Y, Cb and Cr.
    struct Region {
        x: usize,
        y: usize,
        width: usize,
        height: usize,
        colour: [i32; 3],
    }

    /// `testsrc2`'s yellow, blue and cyan bars, which every picture of the clips shows at these places, with the
    /// full colours' BT.601 limited-range values.
    const REGIONS: [Region; 3] = [
        Region {
            x: 128,
            y: 0,
            width: 32,
            height: 16,
            colour: [210, 16, 146],
        },
        Region {
            x: 160,
            y: 16,
            width: 16,
            height: 16,
            colour: [41, 240, 110],
        },
        Region {
            x: 304,
            y: 0,
            width: 16,
            height: 16,
            colour: [170, 166, 16],
        },
    ];

    /// The largest distance of a sample of a 4:2:0 `frame` from its region's colour times `scale`, over the three
    /// planes of every region; samples are `bytes` long (1, or 2 little-endian).
    fn region_error(frame: &VideoFrame, bytes: usize, scale: i32) -> i32 {
        let mut worst = 0;
        for region in &REGIONS {
            for (index, expected) in region.colour.into_iter().enumerate() {
                let shift = usize::from(index > 0);
                let plane = frame.plane(index).unwrap();
                for row in region.y >> shift..(region.y + region.height) >> shift {
                    for column in region.x >> shift..(region.x + region.width) >> shift {
                        let at = row * plane.stride + column * bytes;
                        let sample = if bytes == 1 {
                            i32::from(plane.data[at])
                        } else {
                            i32::from(u16::from_le_bytes([plane.data[at], plane.data[at + 1]]))
                        };
                        worst = worst.max((sample - expected * scale).abs());
                    }
                }
            }
        }
        worst
    }

    #[test]
    fn h264_pictures_have_planes_and_colours() {
        let count = each_picture(H264_AAC_MP4, 0, |frame| {
            assert_eq!(
                (frame.pixel_format(), frame.raw_pixel_format()),
                (
                    PixelFormat::Yuv420p,
                    sys::AVPixelFormat::AV_PIX_FMT_YUV420P as i32
                )
            );
            let luma = frame.plane(0).unwrap();
            assert!(luma.stride >= 320);
            assert_eq!(luma.data.len(), luma.stride * 239 + 320);
            let chroma = frame.plane(1).unwrap();
            assert_eq!(chroma.data.len(), chroma.stride * 119 + 160);
            assert!(frame.plane(2).is_some());
            assert!(frame.plane(3).is_none());
            assert_eq!(
                frame.colour(),
                ColourDescription {
                    matrix: ColourMatrix::Bt709,
                    range: ColourRange::Limited,
                    primaries: ColourPrimaries::Bt709,
                    transfer: ColourTransfer::Bt709,
                    chroma: ChromaLocation::Left,
                }
            );
            assert_eq!(frame.hdr(), HdrMetadata::default());
            assert_eq!(frame.duration(), MediaTime::from_millis(40));
            assert!(region_error(frame, 1, 1) <= 6);
        });
        assert_eq!(count, 50);
    }

    #[test]
    fn hevc_pictures_are_ten_bit_pq() {
        let count = each_picture(HEVC10_FEATURES_MKV, 0, |frame| {
            assert_eq!(
                (frame.pixel_format(), frame.raw_pixel_format()),
                (
                    PixelFormat::Yuv420p10,
                    sys::AVPixelFormat::AV_PIX_FMT_YUV420P10LE as i32
                )
            );
            let luma = frame.plane(0).unwrap();
            assert!(luma.stride >= 640);
            assert_eq!(luma.data.len(), luma.stride * 239 + 640);
            assert!(region_error(frame, 2, 4) <= 24);
            assert_eq!(
                frame.colour(),
                ColourDescription {
                    matrix: ColourMatrix::Bt2020Ncl,
                    range: ColourRange::Limited,
                    primaries: ColourPrimaries::Bt2020,
                    transfer: ColourTransfer::Pq,
                    chroma: ChromaLocation::Left,
                }
            );
        });
        assert_eq!(count, 50);
    }

    /// What `hdr10-meta.mkv` states: x265's `master-display` and `max-cll` as FFmpeg's HEVC decoder reads them.
    const HDR10_METADATA: HdrMetadata = HdrMetadata {
        mastering: Some(MasteringDisplay {
            red: Chromaticity { x: 0.68, y: 0.32 },
            green: Chromaticity { x: 0.265, y: 0.69 },
            blue: Chromaticity { x: 0.15, y: 0.06 },
            white: Chromaticity {
                x: 0.3127,
                y: 0.329,
            },
            min_nits: 0.0001,
            max_nits: 1000.0,
        }),
        content_light: Some(ContentLight {
            max_cll: 1000,
            max_fall: 400,
        }),
    };

    /// The colour of the 10-bit BT.2020 clips with the transfer `transfer`.
    fn bt2020(transfer: ColourTransfer) -> ColourDescription {
        ColourDescription {
            matrix: ColourMatrix::Bt2020Ncl,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt2020,
            transfer,
            chroma: ChromaLocation::Left,
        }
    }

    #[test]
    fn hdr10_pictures_carry_static_metadata() {
        let count = each_picture(HDR10_META_MKV, 0, |frame| {
            assert_eq!(frame.hdr(), HDR10_METADATA);
            assert_eq!(frame.colour(), bt2020(ColourTransfer::Pq));
        });
        assert_eq!(count, 10);
    }

    #[test]
    fn hlg_pictures_have_no_static_metadata() {
        let count = each_picture(HLG_MKV, 0, |frame| {
            assert_eq!(frame.hdr(), HdrMetadata::default());
            assert_eq!(frame.colour(), bt2020(ColourTransfer::Hlg));
        });
        assert_eq!(count, 10);
    }

    #[test]
    fn sd_pictures_are_bt601_without_a_transfer() {
        let count = each_picture(SD601_MP4, 0, |frame| {
            assert_eq!((frame.width(), frame.height()), (720, 576));
            assert_eq!(
                frame.colour(),
                ColourDescription {
                    matrix: ColourMatrix::Bt601,
                    range: ColourRange::Limited,
                    primaries: ColourPrimaries::Bt601Pal,
                    transfer: ColourTransfer::Unspecified,
                    chroma: ChromaLocation::Left,
                }
            );
            assert_eq!(frame.hdr(), HdrMetadata::default());
        });
        assert_eq!(count, 10);
    }

    #[test]
    fn centre_chroma_siting_is_read() {
        let count = each_picture(CHROMA_CENTRE_MKV, 0, |frame| {
            assert_eq!(
                frame.colour(),
                ColourDescription {
                    range: ColourRange::Limited,
                    chroma: ChromaLocation::Centre,
                    ..ColourDescription::default()
                }
            );
        });
        assert_eq!(count, 10);
    }

    #[test]
    fn a_payload_shorter_than_its_struct_is_not_read() {
        let bytes: Vec<u8> = [1000_u32, 400]
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        assert_eq!(
            read_plain::<RawContentLight>(&bytes),
            Some(RawContentLight {
                max_cll: 1000,
                max_fall: 400
            })
        );
        assert_eq!(read_plain::<RawContentLight>(&bytes[..7]), None);
        assert_eq!(read_plain::<RawContentLight>(&[]), None);
    }

    #[test]
    fn av1_pictures_match() {
        let count = each_picture(AV1_FLAC_MKV, 0, |frame| {
            assert_eq!(frame.pixel_format(), PixelFormat::Yuv420p);
            assert_eq!((frame.width(), frame.height()), (320, 240));
            assert!(region_error(frame, 1, 1) <= 6);
            assert_eq!(
                frame.colour(),
                ColourDescription {
                    range: ColourRange::Limited,
                    ..ColourDescription::default()
                }
            );
        });
        assert_eq!(count, 25);
    }

    #[test]
    fn cover_art_has_no_planes() {
        let count = each_picture(HEVC10_FEATURES_MKV, 4, |frame| {
            assert_eq!((frame.width(), frame.height()), (64, 64));
            assert_eq!(
                (frame.pixel_format(), frame.raw_pixel_format()),
                (
                    PixelFormat::Other,
                    sys::AVPixelFormat::AV_PIX_FMT_RGB24 as i32
                )
            );
            assert!(frame.plane(0).is_none());
        });
        assert_eq!(count, 1);
    }

    const S16_PACKED: SampleFormat = SampleFormat {
        kind: SampleKind::S16,
        planar: false,
    };
    const F32_PLANAR: SampleFormat = SampleFormat {
        kind: SampleKind::F32,
        planar: true,
    };

    #[test]
    fn an_empty_audio_frame_holds_nothing() {
        let frame = AudioFrame::new().unwrap();
        assert_eq!(frame.sample_format(), None);
        assert_eq!(
            (
                frame.sample_rate(),
                frame.channel_count(),
                frame.sample_count()
            ),
            (0, 0, 0)
        );
        assert_eq!(frame.channel_position(0), P::Unknown);
        assert!(frame.plane(0).is_none());
        assert_eq!(frame.pts(), None);
        assert_eq!(frame.copy_to_f32_interleaved(&mut [0.0; 8]), 0);
    }

    /// Decodes every frame of the audio stream `stream` of `clip`, calling `check` on each; returns the decoder's
    /// name and how many frames there were. Fails after [`MAX_PACKETS`] packets or [`MAX_FRAMES`] frames without the
    /// end.
    fn each_sound(
        clip: &[u8],
        stream: usize,
        mut check: impl FnMut(&AudioFrame),
    ) -> (String, usize) {
        crate::init().unwrap();
        let (source, interrupt) = memory(clip);
        let mut demuxer = Demuxer::open(source, interrupt).unwrap();
        demuxer.set_active_streams(&[stream]);
        let mut decoder = AudioDecoder::open(&demuxer, stream).unwrap();
        let mut packet = Packet::new().unwrap();
        let mut frame = AudioFrame::new().unwrap();
        let mut count = 0;
        let mut receive = |decoder: &mut AudioDecoder| loop {
            match decoder.receive_frame(&mut frame).unwrap() {
                ReceiveOutcome::Frame => {
                    check(&frame);
                    count += 1;
                    assert!(count <= MAX_FRAMES, "over {MAX_FRAMES} frames");
                }
                outcome => break outcome,
            }
        };
        let mut packets = 0;
        while demuxer.read_packet(&mut packet).unwrap() {
            packets += 1;
            assert!(
                packets <= MAX_PACKETS,
                "no end within {MAX_PACKETS} packets"
            );
            assert_eq!(decoder.send_packet(&packet), Ok(SendOutcome::Accepted));
            assert_eq!(receive(&mut decoder), ReceiveOutcome::NeedsInput);
        }
        decoder.send_end_of_stream().unwrap();
        assert_eq!(receive(&mut decoder), ReceiveOutcome::EndOfStream);
        (decoder.decoder_name().to_owned(), count)
    }

    /// The positions of the first `count` channels of `frame`.
    fn positions(frame: &AudioFrame, count: usize) -> Vec<ChannelPosition> {
        (0..count)
            .map(|index| frame.channel_position(index))
            .collect()
    }

    /// The samples of `frame` as interleaved floats.
    fn floats(frame: &AudioFrame) -> Vec<f32> {
        let mut out = vec![0.0; frame.sample_count() * frame.channel_count()];
        assert_eq!(frame.copy_to_f32_interleaved(&mut out), out.len());
        out
    }

    #[test]
    fn flac_decodes_exactly() {
        let mut bytes = Vec::new();
        let mut all = Vec::new();
        let (name, _) = each_sound(AV1_FLAC_MKV, 1, |frame| {
            assert_eq!(frame.sample_format(), Some(S16_PACKED));
            assert_eq!((frame.sample_rate(), frame.channel_count()), (48_000, 2));
            assert_eq!(
                positions(frame, 3),
                [P::FrontLeft, P::FrontRight, P::Unknown]
            );
            let plane = frame.plane(0).unwrap();
            assert_eq!(plane.len(), frame.sample_count() * 4);
            assert!(frame.plane(1).is_none());
            bytes.extend_from_slice(plane);
            all.extend(floats(frame));
        });
        assert_eq!(name, "flac");
        assert_eq!(bytes.len(), 48_000 * 4);
        assert!(bytes == SINE_1000_500_S16LE_RAW);
        let expected: Vec<f32> = SINE_1000_500_S16LE_RAW
            .chunks_exact(2)
            .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0)
            .collect();
        assert_eq!(all, expected);
    }

    #[test]
    fn ac3_planar_is_interleaved() {
        let mut peaks = [0.0_f32; 6];
        let mut samples = 0;
        each_sound(HEVC10_FEATURES_MKV, 1, |frame| {
            assert_eq!(frame.sample_format(), Some(F32_PLANAR));
            assert_eq!((frame.sample_rate(), frame.channel_count()), (48_000, 6));
            assert_eq!(
                positions(frame, 6),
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
                frame.plane(5).map(<[u8]>::len),
                Some(frame.sample_count() * 4)
            );
            assert!(frame.plane(6).is_none());
            let planes: Vec<&[u8]> = (0..6).map(|index| frame.plane(index).unwrap()).collect();
            for (index, value) in floats(frame).into_iter().enumerate() {
                let (sample, channel) = (index / 6, index % 6);
                let bytes = planes[channel][sample * 4..sample * 4 + 4]
                    .try_into()
                    .unwrap();
                assert_eq!(value.to_bits(), f32::from_ne_bytes(bytes).to_bits());
                peaks[channel] = peaks[channel].max(value.abs());
            }
            samples += frame.sample_count();
        });
        // 63 frames of 1,536 samples, less the 256 of the encoder's delay, which the decoder drops (see the README).
        assert_eq!(samples, 96_512);
        assert!((peaks[2] - 0.125).abs() <= 0.01, "{peaks:?}");
        for channel in [0, 1, 3, 4, 5] {
            assert!(peaks[channel] < 0.01, "{peaks:?}");
        }
    }

    #[test]
    fn aac_decodes_to_two_channels() {
        let mut first = None;
        each_sound(HEVC10_FEATURES_MKV, 2, |frame| {
            assert_eq!(frame.sample_format(), Some(F32_PLANAR));
            assert_eq!(frame.channel_count(), 2);
            assert_eq!(positions(frame, 2), [P::FrontLeft, P::FrontRight]);
            first = first.or(Some(frame.pts()));
        });
        // The first packet is at -21 ms; the decoder drops its 1,024 samples of codec delay and starts at 0.
        assert_eq!(first, Some(Some(MediaTime::ZERO)));
    }

    #[test]
    fn short_buffers_take_whole_frames() {
        let (_, frames) = each_sound(HEVC10_FEATURES_MKV, 1, |frame| {
            let mut out = [9.0_f32; 13];
            assert_eq!(frame.copy_to_f32_interleaved(&mut out), 12);
            assert_eq!(out[12].to_bits(), 9.0_f32.to_bits());
            assert_eq!(frame.copy_to_f32_interleaved(&mut [0.0; 5]), 0);
        });
        assert_eq!(frames, 63);
    }

    #[test]
    fn dsd_decodes_to_pcm() {
        let mut squares = [0.0_f64; 2];
        let mut samples = 0;
        each_sound(SQUARE_DSF, 0, |frame| {
            assert_eq!(frame.sample_format(), Some(F32_PLANAR));
            assert_eq!((frame.sample_rate(), frame.channel_count()), (352_800, 2));
            for (index, value) in floats(frame).into_iter().enumerate() {
                assert!(value.is_finite());
                squares[index % 2] += f64::from(value) * f64::from(value);
            }
            samples += frame.sample_count();
        });
        assert_eq!(samples, 8_192);
        for square in squares {
            assert!(square / 8_192.0 > 0.1, "{squares:?}");
        }
    }

    #[test]
    fn opus_decodes_natively() {
        let mut peak = 0.0_f32;
        let (name, _) = each_sound(OPUS_OGG, 0, |frame| {
            assert_eq!(frame.sample_format(), Some(F32_PLANAR));
            assert_eq!(frame.sample_rate(), 48_000);
            for value in floats(frame) {
                assert!(value.is_finite());
                peak = peak.max(value.abs());
            }
        });
        assert_eq!(name, "opus");
        assert!(peak > 0.01);
    }

    #[test]
    fn custom_layout_frames_keep_positions() {
        let (_, frames) = each_sound(CHANNELS_FR_FL_MOV, 0, |frame| {
            assert_eq!(frame.sample_format(), Some(S16_PACKED));
            assert_eq!(frame.channel_count(), 2);
            assert_eq!(
                positions(frame, 3),
                [P::FrontRight, P::FrontLeft, P::Unknown]
            );
        });
        assert!(frames > 0);
    }

    #[test]
    fn planes_past_the_eighth_lie_in_extended_buffers() {
        let mut frame = AudioFrame::new().unwrap();
        let raw = frame.frame_mut().as_mut_ptr();
        // SAFETY: `raw` is the empty frame `frame` owns, which nothing else uses; `av_frame_get_buffer` allocates one
        // plane per channel for the format, layout and sample count set first (two of them in `extended_buf`), and
        // `av_samples_set_silence` writes zeros into them.
        unsafe {
            (*raw).format = sys::AVSampleFormat::AV_SAMPLE_FMT_FLTP as c_int;
            (*raw).nb_samples = 64;
            sys::av_channel_layout_default(&raw mut (*raw).ch_layout, 10);
            assert_eq!(sys::av_frame_get_buffer(raw, 0), 0);
            assert_eq!((*raw).nb_extended_buf, 2);
            sys::av_samples_set_silence(
                (*raw).extended_data,
                0,
                64,
                10,
                sys::AVSampleFormat::AV_SAMPLE_FMT_FLTP,
            );
        }
        assert_eq!(frame.channel_count(), 10);
        for index in 0..10 {
            assert_eq!(
                frame.plane(index).map(<[u8]>::len),
                Some(256),
                "plane {index}"
            );
        }
        assert!(frame.plane(10).is_none());
        let mut out = [1.0_f32; 641];
        assert_eq!(frame.copy_to_f32_interleaved(&mut out), 640);
        assert!(out[..640].iter().all(|value| value.to_bits() == 0));
        assert_eq!(out[640].to_bits(), 1.0_f32.to_bits());
    }

    #[test]
    fn a_missing_plane_leaves_the_output_alone() {
        let mut frame = AudioFrame::new().unwrap();
        let raw = frame.frame_mut().as_mut_ptr();
        // SAFETY: `raw` is the empty frame `frame` owns, which nothing else uses; `av_frame_get_buffer` allocates one
        // plane per channel (both pointed to by `data`, which `extended_data` points to for so few planes) and
        // `av_samples_set_silence` writes zeros into them. Clearing `data[1]` leaves the buffers, which `buf` owns
        // and frees, untouched.
        unsafe {
            (*raw).format = sys::AVSampleFormat::AV_SAMPLE_FMT_FLTP as c_int;
            (*raw).nb_samples = 4;
            sys::av_channel_layout_default(&raw mut (*raw).ch_layout, 2);
            assert_eq!(sys::av_frame_get_buffer(raw, 0), 0);
            sys::av_samples_set_silence(
                (*raw).extended_data,
                0,
                4,
                2,
                sys::AVSampleFormat::AV_SAMPLE_FMT_FLTP,
            );
            assert_eq!((*raw).extended_data, (&raw mut (*raw).data).cast());
            (*raw).data[1] = ptr::null_mut();
        }
        assert!(frame.plane(0).is_some());
        assert!(frame.plane(1).is_none());
        let mut out = [1.0_f32; 8];
        assert_eq!(frame.copy_to_f32_interleaved(&mut out), 0);
        assert!(out.iter().all(|value| value.to_bits() == 1.0_f32.to_bits()));
    }

    #[test]
    fn plane_sizes_need_a_positive_stride() {
        assert_eq!(plane_size(352, 240, 320), Some((352, 84_448)));
        assert_eq!(plane_size(352, 1, 320), Some((352, 320)));
        assert_eq!(plane_size(352, 0, 320), None);
        assert_eq!(plane_size(-352, 240, 320), None);
    }

    /// A picture of 64 × 4 in a luma buffer cut to `bytes` bytes, whose first pixel is `left` bytes into each row of 96.
    fn cropped(bytes: usize, left: usize) -> VideoFrame {
        let mut frame = VideoFrame::new().unwrap();
        let raw = frame.frame_mut().as_mut_ptr();
        // SAFETY: `raw` is the empty frame `frame` owns, which nothing else uses; `av_buffer_allocz` gives it a buffer of
        // its own, and `left` lies inside that buffer.
        unsafe {
            (*raw).format = sys::AVPixelFormat::AV_PIX_FMT_YUV420P as c_int;
            (*raw).width = 64;
            (*raw).height = 4;
            (*raw).linesize[0] = 96;
            (*raw).buf[0] = sys::av_buffer_allocz(bytes);
            assert!(!(*raw).buf[0].is_null());
            (*raw).data[0] = (*(*raw).buf[0]).data.add(left);
        }
        frame
    }

    #[test]
    fn a_cropped_plane_ends_with_its_last_visible_byte() {
        let frame = cropped(32 + 3 * 96 + 64, 32);
        let plane = frame.plane(0).unwrap();
        assert_eq!((plane.stride, plane.data.len()), (96, 3 * 96 + 64));
        assert!(cropped(32 + 3 * 96 + 63, 32).plane(0).is_none());
    }

    #[test]
    fn planes_must_fit_inside_a_buffer() {
        assert!(fits(1000, 10, 1000, 10));
        assert!(fits(1009, 1, 1000, 10));
        assert!(fits(1004, 0, 1000, 10));
        assert!(!fits(1001, 10, 1000, 10));
        assert!(!fits(1010, 0, 1000, 10));
        assert!(!fits(999, 1, 1000, 10));
    }
}
