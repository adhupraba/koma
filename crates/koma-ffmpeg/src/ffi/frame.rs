//! Decoded frames: one `AVFrame` each, allocated once and refilled by a decoder.

use std::ffi::c_int;
use std::ptr::{self, NonNull};
use std::slice;

use ffmpeg_sys_next as sys;
use koma_core::{ColourDescription, MediaTime, PixelFormat, TimeBase};

use crate::FfmpegError;
use crate::ffi::read_u32;
use crate::formats::{RawColour, colour, has_flag, pixel_format};
use crate::guard::non_null;
use crate::live;
use crate::time::{media_duration, media_time};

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
            }
        }
    }

    /// The start address and size of each buffer that holds the frame's data (`AVFrame.buf`). FFmpeg documents that
    /// every `data` pointer of a frame points inside one of them (`libavutil/frame.h`, line 646, FFmpeg 9.1); a video
    /// frame never needs `extended_buf`.
    fn buffers(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.raw()
            .buf
            .iter()
            .filter_map(|&buffer| NonNull::new(buffer))
            .map(|buffer| {
                // SAFETY: a buffer reference of the frame stays live while the frame holds it, which ends only when a
                // decoder refills the frame (`&mut self`) or the frame drops.
                let buffer = unsafe { buffer.as_ref() };
                (buffer.data.addr(), buffer.size)
            })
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
    frame: Frame,
}

impl VideoFrame {
    /// An empty frame, for [`VideoDecoder::receive_frame`](crate::VideoDecoder::receive_frame) to fill.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when the allocation fails.
    pub fn new() -> Result<VideoFrame, FfmpegError> {
        Frame::new().map(|frame| VideoFrame { frame })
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

    /// Plane `index` of the picture (0 luma, 1 and 2 chroma): `stride × rows` bytes, where `rows` is
    /// [`PixelFormat::plane_rows`] of the height. `None` for a [`PixelFormat::Other`] picture, a plane the format
    /// does not have or the frame does not hold, a negative stride (a picture stored bottom up), and a plane whose last
    /// row would end past the frame's buffer.
    #[must_use]
    pub fn plane(&self, index: usize) -> Option<Plane<'_>> {
        let raw = self.frame.raw();
        self.pixel_format()
            .plane_rows(index, self.height())
            .zip(raw.linesize.get(index).copied())
            .and_then(|(rows, stride)| plane_size(stride, rows))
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

    /// The colour description: matrix, range, primaries and transfer, as the decoder set them on the picture.
    #[must_use]
    pub fn colour(&self) -> ColourDescription {
        colour(self.frame.raw_colour())
    }

    /// The frame, for the decoder to fill.
    pub(crate) fn frame_mut(&mut self) -> &mut Frame {
        &mut self.frame
    }
}

/// One plane of a picture: `data` holds the plane's rows, each `stride` bytes long, of which the picture uses the
/// first (the plane's width in samples × bytes per sample); the rest is padding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plane<'a> {
    /// The plane's bytes: `stride` × the number of rows.
    pub data: &'a [u8],
    /// The distance in bytes from the start of one row to the start of the next.
    pub stride: usize,
}

/// The stride and length in bytes of a plane of `rows` rows that FFmpeg gives with `linesize` `stride`; `None` for a
/// negative stride (bottom-up storage) or a size that does not fit in memory.
fn plane_size(stride: c_int, rows: u32) -> Option<(usize, usize)> {
    usize::try_from(stride)
        .ok()
        .zip(usize::try_from(rows).ok())
        .and_then(|(stride, rows)| stride.checked_mul(rows).map(|len| (stride, len)))
}

/// Whether `len` bytes from address `start` lie inside the buffer of `size` bytes at address `buffer`.
fn fits(start: usize, len: usize, buffer: usize, size: usize) -> bool {
    start
        .checked_sub(buffer)
        .is_some_and(|offset| offset < size && len <= size - offset)
}

#[cfg(test)]
mod tests {
    use koma_core::{ColourMatrix, ColourPrimaries, ColourRange, ColourTransfer};

    use super::*;
    use crate::test_media::{AV1_FLAC_MKV, H264_AAC_MP4, HEVC10_FEATURES_MKV, memory};
    use crate::{Demuxer, Packet, ReceiveOutcome, SendOutcome, VideoDecoder};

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
        assert_eq!(frame.colour(), ColourDescription::default());
    }

    /// Decodes every picture of the video stream `stream` of `clip`, calling `check` on each; returns how many there
    /// were.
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
                }
                outcome => break outcome,
            }
        };
        while demuxer.read_packet(&mut packet).unwrap() {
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
            assert_eq!(luma.data.len(), luma.stride * 240);
            let chroma = frame.plane(1).unwrap();
            assert_eq!(chroma.data.len(), chroma.stride * 120);
            assert!(frame.plane(2).is_some());
            assert!(frame.plane(3).is_none());
            assert_eq!(
                frame.colour(),
                ColourDescription {
                    matrix: ColourMatrix::Bt709,
                    range: ColourRange::Limited,
                    primaries: ColourPrimaries::Bt709,
                    transfer: ColourTransfer::Bt709,
                }
            );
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
            assert_eq!(luma.data.len(), luma.stride * 240);
            assert!(region_error(frame, 2, 4) <= 24);
            assert_eq!(
                frame.colour(),
                ColourDescription {
                    matrix: ColourMatrix::Bt2020Ncl,
                    range: ColourRange::Limited,
                    primaries: ColourPrimaries::Bt2020,
                    transfer: ColourTransfer::Pq,
                }
            );
        });
        assert_eq!(count, 50);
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

    #[test]
    fn plane_sizes_need_a_positive_stride() {
        assert_eq!(plane_size(352, 240), Some((352, 84_480)));
        assert_eq!(plane_size(0, 240), Some((0, 0)));
        assert_eq!(plane_size(-352, 240), None);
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
