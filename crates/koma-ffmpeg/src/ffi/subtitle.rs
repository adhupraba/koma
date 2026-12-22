//! The subtitle decoder and the subtitles it gives.

use std::ffi::{CStr, c_int};
use std::ptr::{self, NonNull};
use std::{mem, slice};

use ffmpeg_sys_next as sys;
use koma_core::MediaTime;

use crate::FfmpegError;
use crate::error::check;
use crate::ffi::decode::{CodecParameters, Decoder, Kind, stream_of_kind};
use crate::ffi::demux::Demuxer;
use crate::ffi::packet::Packet;
use crate::ffi::read_u32;
use crate::formats::has_flag;
use crate::guard::present;
use crate::live;
use crate::subtitle::{self, RawBitmap, RectKind};
use crate::time::{MICROSECONDS, media_time};

/// The `thread_count` of a subtitle decoder: one. FFmpeg's subtitle decoders do not use threads.
const SUBTITLE_THREADS: c_int = 1;

/// A decoder for one subtitle stream, text or bitmap. It copies the stream's codec parameters when opened, so it does
/// not borrow the [`Demuxer`] and can move to its own thread. It keeps them for a bitmap stream, to open its decoder
/// again in [`flush`](SubtitleDecoder::flush).
///
/// Unlike the video and audio decoders it takes one packet and gives at most one [`Subtitle`] at once
/// ([`decode`](SubtitleDecoder::decode)).
///
/// A `SubtitleDecoder` can move to another thread but cannot be shared between threads.
pub struct SubtitleDecoder {
    decoder: Decoder,
    /// The stream's codec parameters and time base, kept for a bitmap codec only.
    reopen: Option<(CodecParameters, sys::AVRational)>,
}

impl SubtitleDecoder {
    /// Opens a decoder for the subtitle stream `stream` (an index into
    /// [`MediaInfo::streams`](crate::MediaInfo::streams)) of `demuxer`.
    ///
    /// # Errors
    /// [`FfmpegError::Ffmpeg`] with `AVERROR(EINVAL)` when the file has no stream `stream` or it is not a subtitle
    /// stream; [`FfmpegError::UnsupportedCodec`] when the build has no decoder for its codec;
    /// [`FfmpegError::OutOfMemory`] or another error when FFmpeg cannot open the decoder.
    pub fn open(demuxer: &Demuxer, stream: usize) -> Result<SubtitleDecoder, FfmpegError> {
        let (parameters, time_base) = stream_of_kind(demuxer, stream, Kind::Subtitle)?;
        // SAFETY: `parameters` belongs to `demuxer`, which stays alive for this call.
        unsafe { CodecParameters::copy(parameters) }.and_then(|parameters| {
            open_context(&parameters, time_base).map(|decoder| {
                let reopen = is_bitmap(&decoder).then_some((parameters, time_base));
                SubtitleDecoder { decoder, reopen }
            })
        })
    }

    /// The ASS script header (`[Script Info]` and styles) that the lines of a text stream refer to; empty for a
    /// bitmap stream.
    #[must_use]
    pub fn subtitle_header(&self) -> &[u8] {
        let context = self.decoder.context.as_ptr();
        // SAFETY: the context is open; FFmpeg sets the header when it opens the decoder.
        let (header, size) =
            unsafe { ((*context).subtitle_header, (*context).subtitle_header_size) };
        NonNull::new(header)
            .zip(usize::try_from(size).ok())
            .map(|(header, size)| {
                // SAFETY: the header holds `size` bytes, which stay until the context is freed with `self`.
                unsafe { slice::from_raw_parts(header.as_ptr(), size) }
            })
            .unwrap_or_default()
    }

    /// The coded size of a bitmap subtitle picture, once the stream has given one. Rectangles are placed within it.
    #[must_use]
    pub fn frame_size(&self) -> Option<(u32, u32)> {
        let context = self.decoder.context.as_ptr();
        // SAFETY: the context is open; FFmpeg writes these only while opening and in `decode`, which takes `&mut self`.
        let (width, height) = unsafe { ((*context).width, (*context).height) };
        subtitle::frame_size(width, height)
    }

    /// Decodes one packet of the decoder's stream (`avcodec_decode_subtitle2`). `None` means the packet gives no
    /// subtitle: it is part of a PGS display set or an empty `mov_text` sample. It can also be most damaged PGS
    /// segments, or a split, damaged or fully transparent `VobSub` packet.
    ///
    /// # Errors
    /// [`FfmpegError::InvalidData`] or another error for data the decoder cannot use; the next packet can be decoded.
    pub fn decode(&mut self, packet: &Packet) -> Result<Option<Subtitle>, FfmpegError> {
        let mut subtitle = Subtitle::empty();
        let mut got: c_int = 0;
        // SAFETY: the context is open and `&mut self` means nothing else uses it; `subtitle.raw` is a zeroed struct
        // that `Subtitle`'s `Drop` frees, `got` is writable and FFmpeg only reads the packet.
        let code = unsafe {
            sys::avcodec_decode_subtitle2(
                self.decoder.context.as_ptr(),
                &raw mut subtitle.raw,
                &raw mut got,
                packet.as_ptr(),
            )
        };
        check(code).map(|_| (got != 0).then_some(subtitle))
    }

    /// Forgets what earlier packets built up, so decoding starts afresh after a seek. FFmpeg 9.1's PGS and DVB
    /// decoders keep their objects through `avcodec_flush_buffers`, so a bitmap stream's decoder is opened again; its
    /// [`frame_size`](SubtitleDecoder::frame_size) is then the one the file's headers give.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] or another error when FFmpeg cannot open a bitmap stream's decoder again; the
    /// decoder then stays as it was. It still holds what it built up before the seek, so do not feed it packets from
    /// after the seek: flush again or open a new decoder.
    pub fn flush(&mut self) -> Result<(), FfmpegError> {
        if let Some((parameters, time_base)) = &self.reopen {
            open_context(parameters, *time_base).map(|decoder| self.decoder = decoder)
        } else {
            self.decoder.flush();
            Ok(())
        }
    }
}

/// An open decoder for the subtitle codec of `parameters`, whose packets' times are in `time_base`.
fn open_context(
    parameters: &CodecParameters,
    time_base: sys::AVRational,
) -> Result<Decoder, FfmpegError> {
    // SAFETY: `parameters` owns a valid struct; `avcodec_find_decoder` returns a static decoder or null.
    let codec = unsafe { sys::avcodec_find_decoder((*parameters.as_ptr()).codec_id) };
    present(codec, FfmpegError::UnsupportedCodec)
        .and_then(|codec| Decoder::alloc(codec, time_base))
        .and_then(|decoder| {
            // SAFETY: `decoder` was just allocated and is not open; `parameters` is valid as above.
            unsafe { decoder.start(parameters.as_ptr(), time_base, SUBTITLE_THREADS, None, 0) }
        })
}

/// Whether the codec of the open `decoder` gives bitmaps (`AV_CODEC_PROP_BITMAP_SUB`).
fn is_bitmap(decoder: &Decoder) -> bool {
    // SAFETY: the context is open, so `avcodec_open2` set `codec_descriptor` to the static descriptor of its codec,
    // which every codec FFmpeg has a decoder for has.
    let properties = unsafe { (*(*decoder.context.as_ptr()).codec_descriptor).props };
    has_flag(properties, sys::AV_CODEC_PROP_BITMAP_SUB)
}

/// One decoded subtitle: what a stream shows from a time on. It owns FFmpeg's `AVSubtitle`, which it frees when
/// dropped.
pub struct Subtitle {
    raw: sys::AVSubtitle,
}

impl Subtitle {
    /// A subtitle that holds nothing, for FFmpeg to fill.
    fn empty() -> Subtitle {
        live::opened();
        Subtitle {
            // SAFETY: `AVSubtitle` holds integers and a pointer, for which all zero bytes are valid.
            raw: unsafe { mem::zeroed() },
        }
    }

    /// The presentation time in the file, from the decoder; `None` when the packets had none.
    #[must_use]
    pub fn pts(&self) -> Option<MediaTime> {
        media_time(self.raw.pts, MICROSECONDS)
    }

    /// How long after [`pts`](Subtitle::pts) the subtitle appears.
    #[must_use]
    pub fn start_offset(&self) -> MediaTime {
        subtitle::start_offset(self.raw.start_display_time)
    }

    /// How long after [`pts`](Subtitle::pts) the subtitle goes; `None` when it stays until the next one (0 or
    /// `u32::MAX` milliseconds).
    #[must_use]
    pub fn end_offset(&self) -> Option<MediaTime> {
        subtitle::end_offset(self.raw.end_display_time)
    }

    /// The rectangles to show, in the decoder's order; none for a subtitle that only clears the one before (PGS,
    /// DVB). Rectangles of other kinds, and bitmaps that are incomplete or too large, are left out.
    pub fn rects(&self) -> impl Iterator<Item = SubtitleRect<'_>> {
        (0..self.raw.num_rects).filter_map(|index| {
            // SAFETY: `rects` holds `num_rects` pointers, each to a rectangle that the decoder filled; they and what
            // they point to stay as they are until `self` is dropped.
            unsafe { rect(*self.raw.rects.add(index as usize)) }
        })
    }
}

impl Drop for Subtitle {
    fn drop(&mut self) {
        // SAFETY: the struct is zeroed or as FFmpeg filled it, and owned solely by `self`; `avsubtitle_free` releases
        // its rectangles and zeroes it.
        unsafe { sys::avsubtitle_free(&raw mut self.raw) };
        live::closed();
    }
}

/// One rectangle of a [`Subtitle`], borrowing its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleRect<'a> {
    /// An ASS event line, `ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text`, in UTF-8.
    Ass(&'a [u8]),
    /// An image.
    Bitmap(BitmapRect<'a>),
}

/// An image of palette indices and its place in the stream's picture
/// ([`SubtitleDecoder::frame_size`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitmapRect<'a> {
    /// The left edge.
    pub x: u32,
    /// The top edge.
    pub y: u32,
    /// The width, from 1 to 16,384.
    pub width: u32,
    /// The height, from 1 to 16,384.
    pub height: u32,
    /// The bytes from the start of one row to the next, at least `width`.
    pub stride: usize,
    /// `stride * height` indices into `palette`; a damaged stream can give an index past its end.
    pub indices: &'a [u8],
    /// Up to 256 colours, `a << 24 | r << 16 | g << 8 | b` with straight alpha.
    pub palette: &'a [u32],
}

/// The rectangle `rect` points to, or `None` when Koma does not read it.
///
/// # Safety
/// `rect` points to a rectangle that is valid for reads for `'a`: its type is written (any value), `ass` is null or a
/// NUL-terminated string, `data[0]` is null or holds `linesize[0] * h` bytes, and `data[1]` is null or holds
/// `nb_colors` (at most 256 are read) aligned `u32`s; what they point to lives for `'a` and does not change.
unsafe fn rect<'a>(rect: *const sys::AVSubtitleRect) -> Option<SubtitleRect<'a>> {
    // SAFETY: the caller's contract.
    let kind = unsafe { read_u32(ptr::addr_of!((*rect).type_)) };
    subtitle::rect_kind(kind).and_then(|kind| match kind {
        // SAFETY: the caller's contract.
        RectKind::Ass => NonNull::new(unsafe { (*rect).ass }).map(|line| {
            // SAFETY: the caller's contract.
            SubtitleRect::Ass(unsafe { CStr::from_ptr(line.as_ptr()) }.to_bytes())
        }),
        // SAFETY: the caller's contract.
        RectKind::Bitmap => unsafe { bitmap(rect) }.map(SubtitleRect::Bitmap),
    })
}

/// The image of the bitmap rectangle `rect` points to, or `None` when it is incomplete or its numbers are refused.
///
/// # Safety
/// As [`rect`].
unsafe fn bitmap<'a>(rect: *const sys::AVSubtitleRect) -> Option<BitmapRect<'a>> {
    // SAFETY: the caller's contract.
    let (raw, indices, palette) = unsafe {
        (
            RawBitmap {
                x: (*rect).x,
                y: (*rect).y,
                width: (*rect).w,
                height: (*rect).h,
                linesize: (*rect).linesize[0],
                colours: (*rect).nb_colors,
            },
            (*rect).data[0],
            (*rect).data[1],
        )
    };
    let geometry = subtitle::bitmap_geometry(raw)?;
    NonNull::new(indices)
        .zip(NonNull::new(palette))
        .map(|(indices, palette)| {
            let length = geometry.stride * geometry.height as usize;
            // SAFETY: by the caller's contract `indices` holds `linesize[0] * h` bytes, which `length` is, and
            // `palette` holds at least the `colours` entries read.
            let (indices, palette) = unsafe {
                (
                    slice::from_raw_parts(indices.as_ptr(), length),
                    slice::from_raw_parts(palette.cast::<u32>().as_ptr(), geometry.colours),
                )
            };
            BitmapRect {
                x: geometry.x,
                y: geometry.y,
                width: geometry.width,
                height: geometry.height,
                stride: geometry.stride,
                indices,
                palette,
            }
        })
}

#[cfg(test)]
mod tests {
    use std::mem::MaybeUninit;

    use super::*;
    use crate::test_media::{
        H264_AAC_MP4, HEVC10_FEATURES_MKV, MAX_PACKETS, SUBS_BITMAP_MKV, SUBS_MOVTEXT_MP4,
        SUBS_PGS_SUP, memory,
    };
    use crate::{StreamKind, live};

    fn open(bytes: &[u8]) -> Demuxer {
        crate::init().unwrap();
        let (source, interrupt) = memory(bytes);
        Demuxer::open(source, interrupt).unwrap()
    }

    fn millis(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    /// The indices of the subtitle streams of `demuxer`.
    fn subtitle_streams(demuxer: &Demuxer) -> Vec<usize> {
        demuxer
            .info()
            .streams
            .iter()
            .filter(|stream| stream.kind == StreamKind::Subtitle)
            .map(|stream| stream.index)
            .collect()
    }

    /// Opens subtitle stream number `nth` (of the subtitle streams) of `bytes` and its decoder, with only that stream
    /// active.
    fn open_subtitles(bytes: &[u8], nth: usize) -> (Demuxer, SubtitleDecoder) {
        let mut demuxer = open(bytes);
        let stream = subtitle_streams(&demuxer)[nth];
        demuxer.set_active_streams(&[stream]);
        let decoder = SubtitleDecoder::open(&demuxer, stream).unwrap();
        (demuxer, decoder)
    }

    /// Reads the next packet, which the file must have, and decodes it.
    fn next(
        demuxer: &mut Demuxer,
        decoder: &mut SubtitleDecoder,
        packet: &mut Packet,
    ) -> Option<Subtitle> {
        assert!(demuxer.read_packet(packet).unwrap());
        decoder.decode(packet).unwrap()
    }

    /// Decodes every packet left; returns the subtitles and the number of packets that gave none.
    fn decode_all(demuxer: &mut Demuxer, decoder: &mut SubtitleDecoder) -> (Vec<Subtitle>, usize) {
        let mut packet = Packet::new().unwrap();
        let mut subtitles = Vec::new();
        let mut packets = 0;
        while demuxer.read_packet(&mut packet).unwrap() {
            packets += 1;
            assert!(
                packets <= MAX_PACKETS,
                "no end within {MAX_PACKETS} packets"
            );
            subtitles.extend(decoder.decode(&packet).unwrap());
        }
        let nothing = packets - subtitles.len();
        (subtitles, nothing)
    }

    /// The ASS lines and the bitmaps of `subtitle`.
    fn parts(subtitle: &Subtitle) -> (Vec<&str>, Vec<BitmapRect<'_>>) {
        let mut lines = Vec::new();
        let mut bitmaps = Vec::new();
        for rect in subtitle.rects() {
            match rect {
                SubtitleRect::Ass(line) => lines.push(std::str::from_utf8(line).unwrap()),
                SubtitleRect::Bitmap(bitmap) => bitmaps.push(bitmap),
            }
        }
        (lines, bitmaps)
    }

    /// The only rectangle of `subtitle`, which must be an ASS line.
    fn only_line(subtitle: &Subtitle) -> &str {
        let (lines, bitmaps) = parts(subtitle);
        assert_eq!((lines.len(), bitmaps.len()), (1, 0));
        lines[0]
    }

    /// The only rectangle of `subtitle`, which must be a bitmap whose indices fill it.
    fn only_bitmap(subtitle: &Subtitle) -> BitmapRect<'_> {
        let (lines, bitmaps) = parts(subtitle);
        assert_eq!((lines.len(), bitmaps.len()), (0, 1));
        let bitmap = bitmaps[0];
        assert!(bitmap.width > 0 && bitmap.height > 0);
        let length = bitmap.stride * usize::try_from(bitmap.height).unwrap();
        assert_eq!(bitmap.indices.len(), length);
        bitmap
    }

    #[test]
    fn srt_gives_ass_lines_and_a_header() {
        let (mut demuxer, mut decoder) = open_subtitles(HEVC10_FEATURES_MKV, 0);
        let header = std::str::from_utf8(decoder.subtitle_header()).unwrap();
        assert!(header.contains("PlayResX: 384"), "{header}");
        assert!(header.contains("PlayResY: 288"), "{header}");
        let (subtitles, nothing) = decode_all(&mut demuxer, &mut decoder);
        assert_eq!((subtitles.len(), nothing), (2, 0));
        assert!(only_line(&subtitles[0]).ends_with(",,Sign one"));
        assert!(only_line(&subtitles[1]).ends_with(",,Sign two"));
        assert_eq!(subtitles[0].pts(), Some(millis(200)));
        assert_eq!(subtitles[0].start_offset(), MediaTime::ZERO);
        assert_eq!(subtitles[0].end_offset(), Some(millis(600)));
        assert_eq!(subtitles[1].pts(), Some(millis(1000)));
        assert_eq!(subtitles[1].end_offset(), Some(millis(800)));
        assert_eq!(decoder.frame_size(), None);
    }

    #[test]
    fn mov_text_gives_ass_lines_and_empty_samples_give_nothing() {
        let (mut demuxer, mut decoder) = open_subtitles(SUBS_MOVTEXT_MP4, 0);
        let (subtitles, nothing) = decode_all(&mut demuxer, &mut decoder);
        assert_eq!(subtitles.len(), 2);
        assert!(nothing > 0, "the clip has empty samples");
        assert!(only_line(&subtitles[0]).ends_with(",,Hello, Koma."));
        assert!(only_line(&subtitles[1]).ends_with(",,Second line."));
        assert_eq!(subtitles[0].pts(), Some(millis(200)));
    }

    #[test]
    fn pgs_gives_a_bitmap_and_then_a_clear() {
        let (mut demuxer, mut decoder) = open_subtitles(SUBS_BITMAP_MKV, 0);
        assert!(decoder.subtitle_header().is_empty());
        let (subtitles, nothing) = decode_all(&mut demuxer, &mut decoder);
        assert_eq!((subtitles.len(), nothing), (4, 0));
        let shown = only_bitmap(&subtitles[0]);
        assert_eq!(
            (shown.x, shown.y, shown.width, shown.height, shown.stride),
            (40, 180, 64, 16, 64)
        );
        assert!(shown.indices.iter().all(|&index| index == 1));
        assert_eq!(shown.palette.len(), 256);
        assert_eq!(shown.palette[1] >> 24, 255);
        assert_eq!(subtitles[0].pts(), Some(millis(200)));
        assert_eq!(subtitles[0].end_offset(), None);
        assert_eq!(decoder.frame_size(), Some((320, 240)));
        assert_eq!(subtitles[1].rects().count(), 0);
        assert_eq!(subtitles[1].pts(), Some(millis(800)));
        let forced = only_bitmap(&subtitles[2]);
        assert_eq!(
            (forced.x, forced.y, forced.width, forced.height),
            (100, 20, 32, 8)
        );
        assert_eq!(subtitles[3].rects().count(), 0);
        assert_eq!(subtitles[3].pts(), Some(millis(1800)));
    }

    /// The time, the end and the place of the bitmap (none for a subtitle that clears) of one subtitle.
    type Cue = (
        Option<MediaTime>,
        Option<MediaTime>,
        Option<(u32, u32, u32, u32)>,
    );

    fn cue(subtitle: &Subtitle) -> Cue {
        let (lines, bitmaps) = parts(subtitle);
        assert!(lines.is_empty() && bitmaps.len() <= 1);
        let place = bitmaps
            .first()
            .map(|bitmap| (bitmap.x, bitmap.y, bitmap.width, bitmap.height));
        (subtitle.pts(), subtitle.end_offset(), place)
    }

    #[test]
    fn vobsub_and_dvb_give_bitmaps() {
        let first = Some((40, 180, 64, 16));
        let second = Some((100, 20, 32, 8));
        // VobSub keeps the end in units of 1,024 ticks of 90 kHz: 600 ms is written as 52 units and read as 591 ms,
        // 800 ms as 70 units and read as 796 ms.
        let vobsub: &[_] = &[(200, 591, first), (1000, 796, second)];
        // FFmpeg's DVB encoder gives every page a time-out of 30 s; a page without regions clears.
        let dvb: &[_] = &[
            (200, 30_000, first),
            (800, 30_000, None),
            (1000, 30_000, second),
            (1800, 30_000, None),
        ];
        for (nth, expected) in [(1, vobsub), (2, dvb)] {
            let (mut demuxer, mut decoder) = open_subtitles(SUBS_BITMAP_MKV, nth);
            let (subtitles, nothing) = decode_all(&mut demuxer, &mut decoder);
            assert_eq!(nothing, 0, "stream {nth}");
            let cues: Vec<Cue> = subtitles.iter().map(cue).collect();
            let expected: Vec<Cue> = expected
                .iter()
                .map(|&(pts, end, place)| (Some(millis(pts)), Some(millis(end)), place))
                .collect();
            assert_eq!(cues, expected, "stream {nth}");
            only_bitmap(&subtitles[0]);
        }
    }

    /// The rectangles `subtitle` holds, 0 when there is none.
    fn rect_count(subtitle: Option<&Subtitle>) -> usize {
        subtitle.map_or(0, |subtitle| subtitle.rects().count())
    }

    #[test]
    fn flush_forgets_a_pgs_display_set() {
        let (mut demuxer, mut decoder) = open_subtitles(SUBS_PGS_SUP, 0);
        let mut packet = Packet::new().unwrap();
        // Everything of the first display set but its end segment.
        for _ in 0..4 {
            assert!(next(&mut demuxer, &mut decoder, &mut packet).is_none());
        }
        decoder.flush().unwrap();
        let after = next(&mut demuxer, &mut decoder, &mut packet);
        assert_eq!(rect_count(after.as_ref()), 0);
    }

    #[test]
    fn flush_forgets_a_dvb_page() {
        let (mut demuxer, mut decoder) = open_subtitles(SUBS_BITMAP_MKV, 2);
        let mut packet = Packet::new().unwrap();
        let shown = next(&mut demuxer, &mut decoder, &mut packet).unwrap();
        only_bitmap(&shown);
        // An end-of-display-set segment of the same page and the marker that ends a packet.
        let page = [packet.data()[2], packet.data()[3]];
        let end = Packet::from_data(&[0x0F, 0x80, page[0], page[1], 0, 0, 0xFF]).unwrap();
        decoder.flush().unwrap();
        let after = decoder.decode(&end).unwrap();
        assert_eq!(rect_count(after.as_ref()), 0);
    }

    #[test]
    fn a_damaged_display_set_is_an_error_and_the_decoder_goes_on() {
        let (mut demuxer, mut decoder) = open_subtitles(SUBS_BITMAP_MKV, 0);
        // An object segment cut off inside its own header is refused.
        let cut_header = Packet::from_data(&[0x15, 0x00]).unwrap();
        assert!(decoder.decode(&cut_header).is_err());
        // One that declares more bytes than follow, and one too short for its fields, give nothing.
        for damaged in [
            &[0x15, 0x00, 0x40, 0x00, 0x00][..],
            &[0x15, 0x00, 0x05, 0x00, 0x00, 0x00, 0xC0, 0x00],
        ] {
            let packet = Packet::from_data(damaged).unwrap();
            assert!(decoder.decode(&packet).unwrap().is_none());
        }
        let mut packet = Packet::new().unwrap();
        let shown = next(&mut demuxer, &mut decoder, &mut packet).unwrap();
        assert_eq!(only_bitmap(&shown).width, 64);
    }

    #[test]
    fn a_display_set_in_several_packets_keeps_the_presentation_time() {
        let (mut demuxer, mut decoder) = open_subtitles(SUBS_PGS_SUP, 0);
        let mut packet = Packet::new().unwrap();
        for _ in 0..4 {
            assert!(next(&mut demuxer, &mut decoder, &mut packet).is_none());
        }
        let shown = next(&mut demuxer, &mut decoder, &mut packet).unwrap();
        assert_eq!(packet.pts(), Some(millis(210)));
        assert_eq!(shown.pts(), Some(millis(200)));
        assert_eq!(only_bitmap(&shown).width, 64);
        assert_eq!(decoder.frame_size(), Some((320, 240)));
    }

    #[test]
    fn packets_without_times_give_a_subtitle_without_one() {
        let (mut demuxer, mut decoder) = open_subtitles(SUBS_PGS_SUP, 0);
        let mut packet = Packet::new().unwrap();
        let mut shown = None;
        for _ in 0..5 {
            assert!(demuxer.read_packet(&mut packet).unwrap());
            let untimed = Packet::from_data(packet.data()).unwrap();
            shown = decoder.decode(&untimed).unwrap();
        }
        assert_eq!(shown.unwrap().pts(), None);
    }

    #[test]
    fn times_come_from_the_subtitle() {
        let mut subtitle = Subtitle::empty();
        subtitle.raw.pts = 2_000_000;
        subtitle.raw.start_display_time = 40;
        subtitle.raw.end_display_time = 900;
        assert_eq!(subtitle.pts(), Some(millis(2000)));
        assert_eq!(subtitle.start_offset(), millis(40));
        assert_eq!(subtitle.end_offset(), Some(millis(900)));
        assert_eq!(subtitle.rects().count(), 0);
    }

    #[test]
    fn opening_a_video_stream_as_subtitles_fails() {
        let demuxer = open(H264_AAC_MP4);
        let invalid = Some(FfmpegError::Ffmpeg {
            code: sys::AVERROR(sys::EINVAL),
        });
        for stream in [0, 1, 9] {
            assert_eq!(SubtitleDecoder::open(&demuxer, stream).err(), invalid);
        }
    }

    #[test]
    fn flush_keeps_the_decoder_usable() {
        let (mut demuxer, mut decoder) = open_subtitles(HEVC10_FEATURES_MKV, 0);
        let (before, _) = decode_all(&mut demuxer, &mut decoder);
        demuxer.seek(MediaTime::ZERO).unwrap();
        decoder.flush().unwrap();
        let (after, _) = decode_all(&mut demuxer, &mut decoder);
        assert_eq!(after.len(), 2);
        // The line numbers start again after a flush.
        assert_eq!(only_line(&before[0]), only_line(&after[0]));
    }

    #[test]
    fn dropping_frees_every_object() {
        let start = live::count();
        let mut demuxer = open(SUBS_BITMAP_MKV);
        let stream = subtitle_streams(&demuxer)[0];
        demuxer.set_active_streams(&[stream]);
        let mut packet = Packet::new().unwrap();
        let opened = live::count();
        let mut decoder = SubtitleDecoder::open(&demuxer, stream).unwrap();
        // A bitmap stream's decoder holds its context and the copied parameters.
        assert_eq!(live::count(), opened + 2);
        let shown = next(&mut demuxer, &mut decoder, &mut packet).unwrap();
        assert_eq!(live::count(), opened + 3);
        // A packet that gives nothing leaves no object behind.
        packet.clear();
        assert!(decoder.decode(&packet).unwrap().is_none());
        assert_eq!(live::count(), opened + 3);
        // Opening the decoder again frees the old context.
        decoder.flush().unwrap();
        assert_eq!(live::count(), opened + 3);
        drop(shown);
        assert_eq!(live::count(), opened + 2);
        drop(decoder);
        assert_eq!(live::count(), opened);
        drop((packet, demuxer));
        assert_eq!(live::count(), start);
    }

    #[test]
    fn a_text_decoder_keeps_no_parameters() {
        let demuxer = open(HEVC10_FEATURES_MKV);
        let stream = subtitle_streams(&demuxer)[0];
        let opened = live::count();
        let mut decoder = SubtitleDecoder::open(&demuxer, stream).unwrap();
        assert_eq!(live::count(), opened + 1);
        decoder.flush().unwrap();
        assert_eq!(live::count(), opened + 1);
        drop(decoder);
        assert_eq!(live::count(), opened);
    }

    #[test]
    fn the_decoder_is_send() {
        fn send<T: Send>() {}
        send::<SubtitleDecoder>();
    }

    /// What `rect` gives for a zeroed rectangle with these fields: a type (also a value that is no `AVSubtitleType`),
    /// an ASS line, and a bitmap two rows high with rows of two bytes and four colours.
    fn read_rect<'a>(
        kind: u32,
        line: Option<&'a CStr>,
        width: c_int,
        indices: Option<&'a [u8; 4]>,
        palette: Option<&'a [u32; 256]>,
    ) -> Option<SubtitleRect<'a>> {
        let mut raw = MaybeUninit::<sys::AVSubtitleRect>::zeroed();
        let raw = raw.as_mut_ptr();
        // SAFETY: `raw` points to a writable rectangle and the type is a 32-bit C enum. Each pointer is null or points
        // to data that lives for `'a` and has the size the other fields give; `rect` only reads it.
        unsafe {
            ptr::addr_of_mut!((*raw).type_).cast::<u32>().write(kind);
            (*raw).w = width;
            (*raw).h = 2;
            (*raw).linesize[0] = 2;
            (*raw).nb_colors = 4;
            (*raw).ass = line.map_or(ptr::null_mut(), |line| line.as_ptr().cast_mut());
            (*raw).data[0] = indices.map_or(ptr::null_mut(), |data| data.as_ptr().cast_mut());
            (*raw).data[1] = palette.map_or(ptr::null_mut(), |data| {
                data.as_ptr().cast_mut().cast::<u8>()
            });
            rect(raw)
        }
    }

    #[test]
    fn only_complete_ass_and_bitmap_rectangles_are_read() {
        let line = c"0,0,Default,,0,0,0,,x";
        let indices = [1_u8; 4];
        let mut palette = [0_u32; 256];
        palette[1] = u32::MAX;
        let (indices, palette) = (Some(&indices), Some(&palette));
        // None, plain text and unknown types are skipped, whatever they hold.
        for kind in [0, 2, 4, 1_000] {
            let read = read_rect(kind, Some(line), 2, indices, palette);
            assert_eq!(read, None, "type {kind}");
        }
        assert_eq!(read_rect(3, None, 2, indices, palette), None);
        assert_eq!(
            read_rect(3, Some(line), 2, None, None),
            Some(SubtitleRect::Ass(line.to_bytes()))
        );
        assert_eq!(read_rect(1, None, 2, None, palette), None);
        assert_eq!(read_rect(1, None, 2, indices, None), None);
        assert_eq!(read_rect(1, None, 0, indices, palette), None);
        assert_eq!(
            read_rect(1, None, 2, indices, palette),
            Some(SubtitleRect::Bitmap(BitmapRect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
                stride: 2,
                indices: &[1; 4],
                palette: &[0, u32::MAX, 0, 0],
            }))
        );
    }
}
