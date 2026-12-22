//! A demuxer: FFmpeg's format context reading a file through Koma's `RandomAccess` (the AVIO context of
//! `ffi::io`), and what the file says about itself.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{self, NonNull};
use std::slice;

use ffmpeg_sys_next as sys;
use koma_core::{Interrupt, MediaTime, RandomAccess, SourceError};

use crate::FfmpegError;
use crate::demux::{TRIES, asks_again, end_or_error, is_returned, retries_forward, seek_micros};
use crate::error::{check, failure, open_result};
use crate::ffi::io::Io;
use crate::ffi::log::{stream_limit_hit, watch_stream_limit};
use crate::ffi::packet::Packet;
use crate::ffi::read_u32;
use crate::formats::{RawColour, channels_to_read, has_flag};
use crate::guard::{guarded, non_null};
use crate::info::{Attachment, MediaInfo, StreamKind};
use crate::io::IoState;
use crate::live;
use crate::probe::{ChapterData, ProbeData, StreamData, chapters_to_copy, map_probe};
use crate::text::{TAG_BYTES, TITLE_MAX, bounded_text};

/// The most streams FFmpeg creates for one file (ADR-0026); it refuses the next one.
const MAX_STREAMS: c_int = 256;

const NATIVE: u32 = sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE as u32;
const CUSTOM: u32 = sys::AVChannelOrder::AV_CHANNEL_ORDER_CUSTOM as u32;

/// An open media file. FFmpeg reads it only through the [`RandomAccess`] given to [`Demuxer::open`], never
/// touching files or the network itself. What the file says about itself is read once, when it is opened.
///
/// A `Demuxer` can move to another thread (the demux thread) but cannot be shared between threads.
pub struct Demuxer {
    context: Context,
    info: MediaInfo,
    /// The interrupt given to [`Demuxer::open`], checked before each read.
    interrupt: Interrupt,
}

// SAFETY: a `Demuxer` owns everything its pointers reach: the format context with its streams and buffered packets,
// the AVIO context with its boxed `IoState` (whose source is `RandomAccess: Send`), and the boxed `Interrupt` (`Send`
// and `Sync`). Packets it fills hold their own references to the bytes they share with it (see `Packet`).
// Nothing else holds those pointers (`stream_parameters`, `codec_private` and `attachments` lend read-only ones for
// the length of a borrow), and FFmpeg ties none of them to the thread that made them, so they can move to another
// thread together. The stream-limit flag is thread-local, but only `open` uses it, before the `Demuxer` exists.
// `Demuxer` stays `!Sync` (its raw pointers make it so, and nothing implements `Sync`): FFmpeg's contexts are not safe
// for concurrent use, and `Io::take_error` relies on no other thread calling into the AVIO context.
unsafe impl Send for Demuxer {}

impl Demuxer {
    /// Opens the file `source` holds and reads its stream information, within FFmpeg's default probe limits
    /// (5,000,000 bytes, and FFmpeg's own analysis duration). `interrupt` stops the source's reads and FFmpeg's
    /// probing.
    ///
    /// [`crate::init`] must have been called first: only the log callback it installs notices that a file has more
    /// than 256 streams, which is then [`FfmpegError::TooManyStreams`].
    ///
    /// # Errors
    /// [`FfmpegError::Interrupted`] when `interrupt` was triggered while opening, even if FFmpeg stopped probing early
    /// and reported success; [`FfmpegError::Source`] (the source's own error) when a read failed, even if FFmpeg read
    /// on as if the file ended there; [`FfmpegError::TooManyStreams`] for more than
    /// 256 streams; [`FfmpegError::TooManyChapters`] for more than 1,000 chapters; [`FfmpegError::InvalidData`]
    /// when the bytes are not media FFmpeg understands; [`FfmpegError::OutOfMemory`] or another error for FFmpeg's
    /// own failures.
    pub fn open(
        source: Box<dyn RandomAccess>,
        interrupt: Interrupt,
    ) -> Result<Demuxer, FfmpegError> {
        let watched = interrupt.clone();
        Context::new(source, interrupt).and_then(|mut context| {
            watch_stream_limit();
            // SAFETY: `Context::new` set the context up, and this is its only opening.
            let code = unsafe { context.format.open() };
            // The interrupt callback can stop the probing between two reads; FFmpeg then reports success with what
            // it found, and no read stored the interrupt (`avformat_find_stream_info`, `libavformat/demux.c`).
            let stored = context
                .io
                .take_error()
                .or_else(|| watched.is_triggered().then_some(SourceError::Interrupted));
            open_result(code, stream_limit_hit(), stored)
                .and_then(|()| {
                    // SAFETY: `open_result` passed, so the context is open.
                    map_probe(&unsafe { probe_data(context.format.0) })
                })
                .map(|info| Demuxer {
                    context,
                    info,
                    interrupt: watched,
                })
        })
    }

    /// What the file says about itself, read when it was opened.
    #[must_use]
    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    /// The files attached to the container, such as fonts, in stream order. A picture attached as a video stream
    /// (cover art) is not one of them.
    pub fn attachments(&self) -> impl Iterator<Item = Attachment<'_>> {
        self.info
            .streams
            .iter()
            .filter(|stream| stream.kind == StreamKind::Attachment)
            .map(|stream| Attachment {
                name: self.stream_tag(stream.index, c"filename"),
                mime: self.stream_tag(stream.index, c"mimetype"),
                data: self.codec_private(stream.index),
            })
    }

    /// The stream's codec header (extradata); empty when there is none or no such stream.
    #[must_use]
    pub fn codec_private(&self, stream: usize) -> &[u8] {
        self.stream_parameters(stream)
            // SAFETY: the parameters are the open context's, which FFmpeg changes only in calls that take
            // `&mut self`, so the bytes stay as they are while `self` is borrowed.
            .map(|(parameters, _)| unsafe { extradata(parameters) })
            .unwrap_or_default()
    }

    /// Whether the format allows its times to jump in the middle of a file, as MPEG-TS does where a broadcast switches
    /// its source. In other formats a large step between two packets is a real gap.
    #[must_use]
    pub fn times_can_jump(&self) -> bool {
        // SAFETY: the context is open, so it has an input format, which FFmpeg defines statically and never changes.
        has_flag(
            unsafe { (*(*self.context.format.0).iformat).flags },
            sys::AVFMT_TS_DISCONT,
        )
    }

    /// Reads the next packet of an active stream into `packet`, releasing what `packet` held: `Ok(true)` when a
    /// packet was read, `Ok(false)` at the end of the file (and on every later call until a seek). `packet` holds a
    /// packet only after `Ok(true)`, and its stream index is always one of [`MediaInfo::streams`]: packets of streams
    /// FFmpeg adds after opening (a new MPEG-TS PID, say) are skipped like those of inactive streams.
    ///
    /// # Errors
    /// [`FfmpegError::Interrupted`] when the interrupt is triggered (checked before FFmpeg is called, which would
    /// first return packets it has buffered) or the source reported it; [`FfmpegError::Source`] (the source's own
    /// error) when a read failed, even if FFmpeg reported the end of the file; [`FfmpegError::InvalidData`] or another
    /// error for damaged data. To read on after an error, clear the interrupt if it was triggered and
    /// [`seek`](Demuxer::seek).
    pub fn read_packet(&mut self, packet: &mut Packet) -> Result<bool, FfmpegError> {
        let ctx = self.context.format.0;
        loop {
            if self.interrupt.is_triggered() {
                return Err(FfmpegError::Interrupted);
            }
            // SAFETY: the context is open and `packet` is a live packet; the `&mut` borrows mean nothing else uses
            // either.
            let mut read = || unsafe { read_frame(ctx, packet.as_mut_ptr()) };
            let mut code = read();
            for _ in 1..TRIES {
                if !asks_again(code) {
                    break;
                }
                code = read();
            }
            // `av_read_frame` returns 0 for a packet and a negative error otherwise (`libavformat/avformat.h`, FFmpeg
            // 9.1); anything but 0 ends the loop, so a misread code can never make it spin on blank packets.
            if code != 0 {
                return end_or_error(code, self.context.io.take_error());
            }
            let index = packet.stream_index();
            // SAFETY: the context is open, and FFmpeg returned a packet of stream `index`, which is below its stream
            // count (`handle_new_packet` in `libavformat/demux.c` asserts it).
            let discard = unsafe { discard_of(ctx, index) };
            if is_returned(index, self.info.streams.len(), discard) {
                let stream = self.info.streams.get(index);
                packet.set_time_base(stream.and_then(|stream| stream.time_base));
                return Ok(true);
            }
        }
    }

    /// Makes FFmpeg read only the streams listed in `streams` (indices into [`MediaInfo::streams`]) and discard
    /// every other stream's packets; an index without a stream is ignored. Every stream is active after opening.
    /// [`read_packet`](Demuxer::read_packet) never returns a packet of an inactive stream, not even one FFmpeg read
    /// before (while opening, FFmpeg reads and keeps packets of every stream). A stream made active gets only packets
    /// FFmpeg has not read yet, so seek after activating one.
    pub fn set_active_streams(&mut self, streams: &[usize]) {
        let ctx = self.context.format.0;
        // SAFETY: the context is open.
        let count = unsafe { stream_count(ctx) };
        for index in 0..count {
            let discard = if streams.contains(&index) {
                sys::AVDiscard::AVDISCARD_DEFAULT
            } else {
                sys::AVDiscard::AVDISCARD_ALL
            };
            // SAFETY: the context is open and `index` is below its stream count; `&mut self` means FFmpeg is not
            // using the context.
            unsafe { (**(*ctx).streams.add(index)).discard = discard };
        }
    }

    /// Moves to the last keyframe at or before `target`, or to the first keyframe when `target` is before it
    /// (`avformat_seek_file` with `max_ts` at the target, then, if FFmpeg refuses although no read failed, `min_ts` at
    /// the target). MPEG-TS,
    /// which has no index, is the exception: there it lands on the last packet decoded at or before `target`,
    /// keyframe or not. `target` is in the file's time, the time [`MediaInfo::start_time`] and the packets use;
    /// accurate seeking (decoding and dropping frames up to the target) is the caller's. Seeking clears a failed read
    /// and the end of the file, so reading resumes after an error or, once the interrupt is cleared, an interrupt.
    ///
    /// # Errors
    /// [`FfmpegError::Source`] or [`FfmpegError::Interrupted`] when FFmpeg could not seek because a read failed;
    /// another error when FFmpeg cannot seek in the file.
    pub fn seek(&mut self, target: MediaTime) -> Result<(), FfmpegError> {
        self.context.io.clear_error();
        let ts = seek_micros(target);
        let ctx = self.context.format.0;
        // SAFETY: the context is open, and `&mut self` means nothing else uses it.
        let first = unsafe { seek_file(ctx, i64::MIN, ts, ts) };
        let stored = self.context.io.take_error();
        let code = if retries_forward(first, stored) {
            // Formats that seek through FFmpeg's generic index refuse a target before their first keyframe
            // (`seek_frame_generic` in `libavformat/seek.c`); the first keyframe after the target is then the one.
            // SAFETY: as above.
            unsafe { seek_file(ctx, ts, ts, i64::MAX) }
        } else {
            first
        };
        let result = if code < 0 {
            // A read made by the retry can have failed too.
            Err(failure(code, stored.or(self.context.io.take_error())))
        } else {
            Ok(())
        };
        // Drop what the seek's own reads left behind, so reading starts afresh: a demuxer can seek despite a failed
        // read (of an index at the end of the file, say), and a failed read leaves the AVIO context's `error` set.
        self.context.io.clear_error();
        result
    }

    /// The codec parameters and time base of stream `stream`, for a decoder to copy, or `None` when the file has no
    /// such stream. The pointer is valid while `self` is borrowed.
    pub(crate) fn stream_parameters(
        &self,
        stream: usize,
    ) -> Option<(*const sys::AVCodecParameters, sys::AVRational)> {
        self.stream(stream).map(|stream| {
            // SAFETY: the stream is one of the open context's; every stream has codec parameters.
            unsafe { ((*stream).codecpar.cast_const(), (*stream).time_base) }
        })
    }

    /// Stream `index` of the file, or `None` when `info` lists no such stream. The pointer is valid while `self` is
    /// borrowed.
    fn stream(&self, index: usize) -> Option<*const sys::AVStream> {
        self.info.streams.get(index).map(|_| {
            // SAFETY: the context is open and has at least as many streams as `info` lists (FFmpeg only adds
            // streams), so `index` is in bounds.
            unsafe { (*(*self.context.format.0).streams.add(index)).cast_const() }
        })
    }

    /// The `key` tag of stream `index`, cut at [`TITLE_MAX`]; empty when there is no such tag or stream.
    fn stream_tag(&self, index: usize, key: &CStr) -> String {
        self.stream(index)
            // SAFETY: the stream is one of the open context's, so its metadata is that context's dictionary.
            .and_then(|stream| unsafe { tag((*stream).metadata, key) })
            .map(|bytes| bounded_text(&bytes, TITLE_MAX))
            .unwrap_or_default()
    }
}

/// The FFmpeg state of one file. The fields drop in order: the format context first, then the AVIO context it
/// reads through (with the source), then the interrupt its callback reads.
struct Context {
    format: Format,
    io: Io,
    /// Kept alive for the format context's interrupt callback.
    _interrupt: BoxedInterrupt,
}

impl Context {
    /// A format context set up to read `source`, not opened yet.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when an allocation fails.
    fn new(source: Box<dyn RandomAccess>, interrupt: Interrupt) -> Result<Context, FfmpegError> {
        let boxed = BoxedInterrupt::new(interrupt.clone());
        Io::new(IoState::new(source, interrupt)).and_then(|io| {
            Format::new().map(|format| {
                // SAFETY: `format` was just allocated, is not open and nothing else uses it; `io` and `boxed` move
                // into the same `Context` and drop after `format`, so both pointers outlive the format context.
                unsafe { configure(format.0, io.as_ptr(), boxed.as_opaque()) };
                Context {
                    format,
                    io,
                    _interrupt: boxed,
                }
            })
        })
    }
}

/// A format context, allocated by [`Format::new`] and opened by [`Format::open`]. Dropping it closes and frees it;
/// when opening fails FFmpeg frees it itself and leaves null, which closing ignores.
struct Format(*mut sys::AVFormatContext);

impl Format {
    /// A format context with FFmpeg's defaults.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when the allocation fails.
    fn new() -> Result<Format, FfmpegError> {
        // SAFETY: the function takes no arguments and returns a context with FFmpeg's defaults, or null.
        non_null(unsafe { sys::avformat_alloc_context() }).map(|ctx| {
            live::opened();
            Format(ctx.as_ptr())
        })
    }

    /// Opens the file (`avformat_open_input`), then reads its stream information (`avformat_find_stream_info`);
    /// returns FFmpeg's last code, negative on failure.
    ///
    /// # Safety
    /// The context was set up by [`configure`] and is not open yet. (Without an AVIO context FFmpeg would open the
    /// empty URL itself.)
    unsafe fn open(&mut self) -> c_int {
        // SAFETY: the caller's contract; on failure FFmpeg frees the context and writes null to `self.0`. No URL,
        // format or options are given: the AVIO context is the input.
        let code = unsafe {
            sys::avformat_open_input(&raw mut self.0, ptr::null(), ptr::null(), ptr::null_mut())
        };
        check(code).map_or(code, |_| {
            // SAFETY: the context is open; no per-stream options are given.
            unsafe { sys::avformat_find_stream_info(self.0, ptr::null_mut()) }
        })
    }
}

impl Drop for Format {
    fn drop(&mut self) {
        // SAFETY: `self.0` is the context this owner allocated, open or not, or null after a failed open, which
        // `avformat_close_input` ignores. `AVFMT_FLAG_CUSTOM_IO` is set, so FFmpeg leaves the AVIO context alone.
        unsafe { sys::avformat_close_input(&raw mut self.0) };
        live::closed();
    }
}

/// The [`Interrupt`] that FFmpeg's interrupt callback reads, boxed so its address stays fixed while the format
/// context holds it.
struct BoxedInterrupt(NonNull<Interrupt>);

impl BoxedInterrupt {
    /// Boxes `interrupt`.
    fn new(interrupt: Interrupt) -> BoxedInterrupt {
        live::opened();
        BoxedInterrupt(NonNull::from(Box::leak(Box::new(interrupt))))
    }

    /// The pointer FFmpeg passes to [`interrupted`].
    fn as_opaque(&self) -> *mut c_void {
        self.0.as_ptr().cast()
    }
}

impl Drop for BoxedInterrupt {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `Box::leak` in `new`, and the format context that used it is gone.
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
        live::closed();
    }
}

/// Points the format context `ctx` at the AVIO context `pb`, which FFmpeg must leave open
/// (`AVFMT_FLAG_CUSTOM_IO`), limits it to [`MAX_STREAMS`] and installs [`interrupted`] with `interrupt`.
///
/// # Safety
/// `ctx` is an allocated context that is not open and that nothing else uses; `pb` and `interrupt` (a boxed
/// [`Interrupt`]) stay valid until `ctx` is freed.
unsafe fn configure(
    ctx: *mut sys::AVFormatContext,
    pb: *mut sys::AVIOContext,
    interrupt: *mut c_void,
) {
    // SAFETY: the caller's contract makes `ctx` valid for writes.
    unsafe {
        (*ctx).pb = pb;
        (*ctx).flags |= sys::AVFMT_FLAG_CUSTOM_IO;
        (*ctx).max_streams = MAX_STREAMS;
        (*ctx).interrupt_callback = sys::AVIOInterruptCB {
            callback: Some(interrupted),
            opaque: interrupt,
        };
    }
}

/// FFmpeg's interrupt callback: non-zero (stop) when the stream's interrupt is triggered.
unsafe extern "C" fn interrupted(opaque: *mut c_void) -> c_int {
    guarded(1, || {
        // SAFETY: `opaque` is the context's boxed `Interrupt` (`configure`), alive while the context is; it is
        // only read.
        let interrupt = unsafe { &*opaque.cast::<Interrupt>() };
        c_int::from(interrupt.is_triggered())
    })
}

/// Releases what `packet` holds, then reads the next packet into it (`av_read_frame`, which would overwrite a
/// packet's data without releasing it); returns FFmpeg's code.
///
/// # Safety
/// `ctx` is an open format context and `packet` a live packet; nothing else uses either.
unsafe fn read_frame(ctx: *mut sys::AVFormatContext, packet: *mut sys::AVPacket) -> c_int {
    // SAFETY: the caller's contract.
    unsafe {
        sys::av_packet_unref(packet);
        sys::av_read_frame(ctx, packet)
    }
}

/// `avformat_seek_file` over every stream (`-1`, times in microseconds) to the keyframe nearest `ts` within
/// `min_ts..=max_ts`; returns FFmpeg's code.
///
/// # Safety
/// `ctx` is an open format context that nothing else uses.
unsafe fn seek_file(ctx: *mut sys::AVFormatContext, min_ts: i64, ts: i64, max_ts: i64) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { sys::avformat_seek_file(ctx, -1, min_ts, ts, max_ts, 0) }
}

/// The `discard` setting of stream `index` of the format context `ctx`, read as a plain integer like the other enum
/// fields.
///
/// # Safety
/// `ctx` is an open format context and `index` is below its stream count.
unsafe fn discard_of(ctx: *const sys::AVFormatContext, index: usize) -> c_int {
    // SAFETY: the caller's contract; every stream pointer below the count is valid.
    unsafe {
        ptr::addr_of!((**(*ctx).streams.add(index)).discard)
            .cast::<c_int>()
            .read()
    }
}

/// The number of streams of the open format context `ctx`.
///
/// # Safety
/// `ctx` is an open format context.
unsafe fn stream_count(ctx: *const sys::AVFormatContext) -> usize {
    // SAFETY: the caller's contract.
    usize::try_from(unsafe { (*ctx).nb_streams }).unwrap_or(0)
}

/// Copies what FFmpeg read about the file: the container's times, the chapters (at most one past the limit,
/// [`chapters_to_copy`]) and every stream.
///
/// # Safety
/// `ctx` is an open format context.
unsafe fn probe_data(ctx: *mut sys::AVFormatContext) -> ProbeData {
    // SAFETY: the caller's contract; an open context holds `nb_chapters` chapter pointers and `nb_streams` stream
    // pointers, and only indices below those counts are read.
    unsafe {
        let chapter_count = usize::try_from((*ctx).nb_chapters).unwrap_or(0);
        let stream_count = stream_count(ctx);
        ProbeData {
            start_time: (*ctx).start_time,
            duration: (*ctx).duration,
            chapter_count,
            chapters: (0..chapters_to_copy(chapter_count))
                .map(|index| chapter_data(*(*ctx).chapters.add(index)))
                .collect(),
            streams: (0..stream_count)
                .map(|index| stream_data(ctx, *(*ctx).streams.add(index)))
                .collect(),
        }
    }
}

/// Copies one chapter.
///
/// # Safety
/// `chapter` is a chapter of an open format context.
unsafe fn chapter_data(chapter: *const sys::AVChapter) -> ChapterData {
    // SAFETY: the caller's contract.
    unsafe {
        ChapterData {
            time_base: pair((*chapter).time_base),
            start: (*chapter).start,
            title: tag((*chapter).metadata, c"title"),
        }
    }
}

/// Copies one stream: its numbers, tags and codec parameters. The media type, the colour codes and the channel
/// order are read as plain integers: a value outside the bindings' Rust enums would be undefined behaviour, and
/// Matroska passes colour codes from the file through unchecked. The codec id is read as the enum: FFmpeg sets it
/// from its own tables, never from the file's bytes.
///
/// # Safety
/// `stream` is a stream of the open format context `ctx`.
unsafe fn stream_data(ctx: *mut sys::AVFormatContext, stream: *mut sys::AVStream) -> StreamData {
    // SAFETY: the caller's contract; every stream has codec parameters (`avformat_new_stream` allocates them), and
    // `av_guess_sample_aspect_ratio` accepts a null frame.
    unsafe {
        let par = (*stream).codecpar;
        let layout = ptr::addr_of!((*par).ch_layout);
        let order = read_u32(ptr::addr_of!((*layout).order));
        let channel_count = (*layout).nb_channels;
        StreamData {
            media_type: ptr::addr_of!((*par).codec_type).cast::<i32>().read(),
            codec: codec_name((*par).codec_id),
            time_base: pair((*stream).time_base),
            start_time: (*stream).start_time,
            duration: (*stream).duration,
            disposition: (*stream).disposition,
            language: tag((*stream).metadata, c"language"),
            title: tag((*stream).metadata, c"title"),
            width: (*par).width,
            height: (*par).height,
            sample_aspect_ratio: pair(sys::av_guess_sample_aspect_ratio(
                ctx,
                stream,
                ptr::null_mut(),
            )),
            frame_rate: pair((*stream).avg_frame_rate),
            format: (*par).format,
            colour: RawColour {
                matrix: read_u32(ptr::addr_of!((*par).color_space)),
                range: read_u32(ptr::addr_of!((*par).color_range)),
                primaries: read_u32(ptr::addr_of!((*par).color_primaries)),
                transfer: read_u32(ptr::addr_of!((*par).color_trc)),
                chroma: read_u32(ptr::addr_of!((*par).chroma_location)),
            },
            sample_rate: (*par).sample_rate,
            channel_order: order,
            channel_count,
            // The union holds the mask for a native order and the map for a custom one.
            channel_mask: if order == NATIVE { (*layout).u.mask } else { 0 },
            channel_ids: if order == CUSTOM {
                custom_ids((*layout).u.map, channel_count)
            } else {
                Vec::new()
            },
        }
    }
}

/// The raw `id` of each of the first channels (at most `MAX_CHANNELS`, [`channels_to_read`]) of a custom layout's
/// `map`; the ids are read as integers because the file can give any value.
///
/// # Safety
/// `map` is null or holds `count` entries.
unsafe fn custom_ids(map: *const sys::AVChannelCustom, count: c_int) -> Vec<i32> {
    NonNull::new(map.cast_mut()).map_or_else(Vec::new, |map| {
        (0..channels_to_read(count))
            // SAFETY: the caller's contract; `channels_to_read` stays below `count`.
            .map(|index| unsafe {
                ptr::addr_of!((*map.as_ptr().add(index)).id)
                    .cast::<i32>()
                    .read()
            })
            .collect()
    })
}

/// The codec header (extradata) of `parameters`; empty when there is none.
///
/// # Safety
/// `parameters` are a stream's codec parameters, and they stay unchanged for `'a`.
unsafe fn extradata<'a>(parameters: *const sys::AVCodecParameters) -> &'a [u8] {
    // SAFETY: the caller's contract. Only these two fields are read; no reference to the whole struct is made.
    let (data, size) = unsafe { ((*parameters).extradata, (*parameters).extradata_size) };
    NonNull::new(data)
        .zip(usize::try_from(size).ok())
        .map(|(data, size)| {
            // SAFETY: `extradata` holds `extradata_size` bytes until the parameters change.
            unsafe { slice::from_raw_parts(data.as_ptr(), size) }
        })
        .unwrap_or_default()
}

/// A rational as (numerator, denominator).
fn pair(value: sys::AVRational) -> (i32, i32) {
    (value.num, value.den)
}

/// FFmpeg's name of codec `id`, such as "h264".
fn codec_name(id: sys::AVCodecID) -> String {
    // SAFETY: `avcodec_get_name` returns a static NUL-terminated string, never null (`libavcodec/codec_id.h`,
    // FFmpeg 9.1).
    unsafe { CStr::from_ptr(sys::avcodec_get_name(id)) }
        .to_string_lossy()
        .into_owned()
}

/// The bytes of the first `key` entry of `dict` (FFmpeg compares keys case-insensitively), at most [`TAG_BYTES`].
///
/// # Safety
/// `dict` is null or a dictionary of an open format context.
unsafe fn tag(dict: *const sys::AVDictionary, key: &CStr) -> Option<Vec<u8>> {
    // SAFETY: `av_dict_get` accepts a null dictionary and returns null or an entry of `dict`.
    let entry = unsafe { sys::av_dict_get(dict, key.as_ptr(), ptr::null(), 0) };
    NonNull::new(entry).map(|entry| {
        // SAFETY: an entry's value is a NUL-terminated string the dictionary owns.
        unsafe { c_bytes((*entry.as_ptr()).value, TAG_BYTES) }
    })
}

/// The bytes of the NUL-terminated string `text`, at most `max` of them: reading stops at the NUL or after `max`
/// bytes, so a huge value costs no more than a short one.
///
/// # Safety
/// `text` points to a NUL-terminated string.
unsafe fn c_bytes(text: *const c_char, max: usize) -> Vec<u8> {
    (0..max)
        // SAFETY: the caller's contract; reading stops at the NUL, so no byte past the string is read.
        .map(|index| unsafe { text.add(index).cast::<u8>().read() })
        .take_while(|byte| *byte != 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use koma_core::fakes::MemoryRandomAccess;
    use koma_core::{
        ChannelPosition as P, ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries,
        ColourRange, ColourTransfer, MediaTime, PixelFormat, SourceError, TimeBase,
    };

    use super::*;
    use crate::info::{
        AudioInfo, ChapterInfo, Disposition, Rational, StreamInfo, StreamKind, VideoInfo,
    };
    use crate::live;
    use crate::test_media::{
        AV1_FLAC_MKV, CHANNELS_FR_FL_MOV, CHROMA_CENTRE_MKV, COVER_PNG, FailingAfter, H264_AAC_MP4,
        H264_AAC_TS, HEVC10_FEATURES_MKV, OPUS_OGG, PanickingAfter, SQUARE_DSF, STREAMS_257_MKV,
        SUBS_ASS_FONT_MKV, Unsized, memory,
    };

    /// Opens `bytes` after `init()`, which the stream limit needs.
    fn open(bytes: &[u8]) -> Result<Demuxer, FfmpegError> {
        crate::init().unwrap();
        let (source, interrupt) = memory(bytes);
        Demuxer::open(source, interrupt)
    }

    #[test]
    fn times_can_jump_in_mpeg_ts_only() {
        assert!(open(H264_AAC_TS).unwrap().times_can_jump());
        for clip in [H264_AAC_MP4, HEVC10_FEATURES_MKV] {
            assert!(!open(clip).unwrap().times_can_jump());
        }
    }

    /// The index of the file's ASS subtitle stream.
    fn ass_stream(demuxer: &Demuxer) -> usize {
        let streams = &demuxer.info().streams;
        streams.iter().position(|s| s.codec == "ass").unwrap()
    }

    #[test]
    fn the_attached_font_is_listed() {
        let demuxer = open(SUBS_ASS_FONT_MKV).unwrap();
        let attachments: Vec<_> = demuxer.attachments().collect();
        assert_eq!(
            attachments,
            [Attachment {
                name: "InstrumentSans-Medium.ttf".into(),
                mime: "application/x-truetype-font".into(),
                data: include_bytes!("../../../../assets/fonts/InstrumentSans-Medium.ttf"),
            }]
        );
    }

    #[test]
    fn a_file_without_attachments_lists_none() {
        assert_eq!(open(H264_AAC_MP4).unwrap().attachments().count(), 0);
    }

    #[test]
    fn an_image_attachment_is_not_listed() {
        let demuxer = open(HEVC10_FEATURES_MKV).unwrap();
        assert!(demuxer.info().streams[4].disposition.attached_pic);
        assert_eq!(demuxer.attachments().count(), 0);
    }

    #[test]
    fn codec_private_of_an_ass_stream_is_its_header() {
        let demuxer = open(SUBS_ASS_FONT_MKV).unwrap();
        let header = demuxer.codec_private(ass_stream(&demuxer));
        let header = std::str::from_utf8(header).unwrap();
        assert!(header.starts_with("[Script Info]"), "{header}");
        assert!(header.contains("[Events]"), "{header}");
    }

    #[test]
    fn a_stream_without_the_tag_and_a_missing_stream_have_no_tag() {
        let demuxer = open(HEVC10_FEATURES_MKV).unwrap();
        assert!(demuxer.stream_tag(0, c"filename").is_empty());
        assert!(demuxer.stream_tag(99, c"filename").is_empty());
    }

    #[test]
    fn codec_private_of_a_missing_stream_is_empty() {
        let demuxer = open(HEVC10_FEATURES_MKV).unwrap();
        assert!(demuxer.codec_private(99).is_empty());
        // Its SubRip stream has no codec header.
        assert!(demuxer.codec_private(3).is_empty());
    }

    /// Opens `bytes` behind a source whose reads fail with `error` from `limit` on, wherever they start.
    fn open_failing_after(
        bytes: &[u8],
        limit: u64,
        error: SourceError,
    ) -> Result<Demuxer, FfmpegError> {
        crate::init().unwrap();
        let source = FailingAfter::new(bytes, limit, error);
        Demuxer::open(Box::new(source), Interrupt::new())
    }

    /// Opens `bytes` behind a source whose reads fail with `error` at `offset`.
    fn open_failing_at(
        bytes: &[u8],
        offset: u64,
        error: SourceError,
    ) -> Result<Demuxer, FfmpegError> {
        crate::init().unwrap();
        let interrupt = Interrupt::new();
        let source =
            MemoryRandomAccess::new(bytes.to_vec(), interrupt.clone()).failing_at(offset, error);
        Demuxer::open(Box::new(source), interrupt)
    }

    /// The stream's video description, if it is a video stream.
    fn as_video(stream: &StreamInfo) -> Option<&VideoInfo> {
        match &stream.kind {
            StreamKind::Video(video) => Some(video),
            _ => None,
        }
    }

    /// The stream's audio description, if it is an audio stream.
    fn as_audio(stream: &StreamInfo) -> Option<&AudioInfo> {
        match &stream.kind {
            StreamKind::Audio(audio) => Some(audio),
            _ => None,
        }
    }

    fn video(stream: &StreamInfo) -> &VideoInfo {
        as_video(stream).unwrap()
    }

    fn audio(stream: &StreamInfo) -> &AudioInfo {
        as_audio(stream).unwrap()
    }

    fn millis(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    fn rational(num: u32, den: u32) -> Rational {
        Rational { num, den }
    }

    fn stereo(sample_rate: u32) -> AudioInfo {
        AudioInfo {
            sample_rate: Some(sample_rate),
            channel_count: 2,
            channel_positions: vec![P::FrontLeft, P::FrontRight],
        }
    }

    /// Reads like `memory`, except that while its count is above zero each read fails with `TimedOut` and lowers the
    /// count: `usize::MAX` fails every read, `n` the next `n` reads.
    struct FailingReads(MemoryRandomAccess, Arc<AtomicUsize>);

    impl RandomAccess for FailingReads {
        fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
            let failing = self
                .1
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                    count.checked_sub(1)
                });
            match failing {
                Ok(_) => Err(SourceError::TimedOut),
                Err(_) => self.0.read_at(offset, buf),
            }
        }

        fn size(&self) -> Option<u64> {
            self.0.size()
        }
    }

    /// Opens `bytes` behind a [`FailingReads`] with no failures yet; returns the demuxer, the source's count and the
    /// interrupt.
    fn open_with_failing_reads(bytes: &[u8]) -> (Demuxer, Arc<AtomicUsize>, Interrupt) {
        crate::init().unwrap();
        let failures = Arc::new(AtomicUsize::new(0));
        let memory = MemoryRandomAccess::new(bytes.to_vec(), Interrupt::new());
        let source = FailingReads(memory, Arc::clone(&failures));
        let interrupt = Interrupt::new();
        let demuxer = Demuxer::open(Box::new(source), interrupt.clone()).unwrap();
        (demuxer, failures, interrupt)
    }

    /// What a test notes of a packet.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Seen {
        stream: usize,
        pts: Option<MediaTime>,
        dts: Option<MediaTime>,
        duration: Option<MediaTime>,
        keyframe: bool,
        size: usize,
    }

    impl Seen {
        fn of(packet: &Packet) -> Seen {
            Seen {
                stream: packet.stream_index(),
                pts: packet.pts(),
                dts: packet.dts(),
                duration: packet.duration(),
                keyframe: packet.is_keyframe(),
                size: packet.data().len(),
            }
        }
    }

    /// Reads at most `limit` packets, stopping at the first result other than `Ok(true)`; returns what each packet
    /// held and that result (`Ok(true)` when the limit was reached).
    fn read(demuxer: &mut Demuxer, limit: usize) -> (Vec<Seen>, Result<bool, FfmpegError>) {
        let mut packet = Packet::new().unwrap();
        let mut seen = Vec::new();
        while seen.len() < limit {
            match demuxer.read_packet(&mut packet) {
                Ok(true) => seen.push(Seen::of(&packet)),
                other => return (seen, other),
            }
        }
        (seen, Ok(true))
    }

    /// The next packet of stream 0 (the video stream of every clip read here).
    fn next_video(demuxer: &mut Demuxer) -> Seen {
        let (seen, _) = read(demuxer, 1000);
        *seen.iter().find(|packet| packet.stream == 0).unwrap()
    }

    /// The packets of `stream` among `seen`.
    fn of_stream(seen: &[Seen], stream: usize) -> Vec<Seen> {
        seen.iter()
            .filter(|packet| packet.stream == stream)
            .copied()
            .collect()
    }

    const DEFAULT: Disposition = Disposition {
        default: true,
        forced: false,
        hearing_impaired: false,
        visual_impaired: false,
        attached_pic: false,
    };

    #[test]
    fn an_mp4_is_described() {
        let demuxer = open(H264_AAC_MP4).unwrap();
        let info = demuxer.info();
        assert_eq!(info.start_time, Some(MediaTime::ZERO));
        assert_eq!(info.duration, Some(millis(2000)));
        assert!(info.chapters.is_empty());
        assert_eq!(info.streams.len(), 2);
        let video_stream = &info.streams[0];
        assert_eq!(
            (video_stream.index, video_stream.codec.as_str()),
            (0, "h264")
        );
        assert_eq!(video_stream.language.as_deref(), Some("und"));
        assert_eq!(video_stream.disposition, DEFAULT);
        assert_eq!(
            video(video_stream),
            &VideoInfo {
                width: Some(320),
                height: Some(240),
                sample_aspect_ratio: Some(rational(1, 1)),
                frame_rate: Some(rational(25, 1)),
                pixel_format: PixelFormat::Yuv420p,
                raw_pixel_format: sys::AVPixelFormat::AV_PIX_FMT_YUV420P as i32,
                colour: ColourDescription {
                    matrix: ColourMatrix::Bt709,
                    range: ColourRange::Limited,
                    primaries: ColourPrimaries::Bt709,
                    transfer: ColourTransfer::Bt709,
                    chroma: ChromaLocation::Left,
                },
            }
        );
        let audio_stream = &info.streams[1];
        assert_eq!(
            (audio_stream.index, audio_stream.codec.as_str()),
            (1, "aac")
        );
        assert_eq!(audio_stream.disposition, DEFAULT);
        assert_eq!(audio(audio_stream), &stereo(48_000));
        assert_eq!(audio_stream.time_base, TimeBase::new(1, 48_000));
    }

    #[test]
    fn a_matroska_file_is_described() {
        let demuxer = open(HEVC10_FEATURES_MKV).unwrap();
        let info = demuxer.info();
        // The first AAC packet is at -21 ms, but FFmpeg 9.1 adds the stream's codec delay (1,024 samples of
        // priming, Matroska's CodecDelay) to an audio stream's start (`libavformat/demux.c`, lines 927 to 943).
        assert_eq!(info.start_time, Some(MediaTime::ZERO));
        assert_eq!(info.duration, Some(millis(2021)));
        assert_eq!(
            info.chapters,
            vec![
                ChapterInfo {
                    start: MediaTime::ZERO,
                    title: Some("Opening".into()),
                },
                ChapterInfo {
                    start: millis(1000),
                    title: Some("Ending".into()),
                },
            ]
        );
        let tags: Vec<_> = info
            .streams
            .iter()
            .map(|stream| {
                (
                    stream.codec.as_str(),
                    stream.language.as_deref(),
                    stream.title.as_deref(),
                    stream.disposition,
                )
            })
            .collect();
        let forced = Disposition {
            forced: true,
            ..Disposition::default()
        };
        let cover = Disposition {
            attached_pic: true,
            ..Disposition::default()
        };
        assert_eq!(
            tags,
            [
                ("hevc", None, None, DEFAULT),
                ("ac3", Some("eng"), Some("Main"), DEFAULT),
                (
                    "aac",
                    Some("jpn"),
                    Some("Commentary"),
                    Disposition::default()
                ),
                ("subrip", Some("eng"), Some("Signs"), forced),
                ("png", None, None, cover),
            ]
        );
        assert_eq!(as_audio(&info.streams[0]), None);
        assert_eq!(as_video(&info.streams[1]), None);
        let hevc = video(&info.streams[0]);
        assert_eq!(info.streams[0].duration, None);
        assert_eq!(hevc.pixel_format, PixelFormat::Yuv420p10);
        assert_eq!(
            hevc.colour,
            ColourDescription {
                matrix: ColourMatrix::Bt2020Ncl,
                range: ColourRange::Limited,
                primaries: ColourPrimaries::Bt2020,
                transfer: ColourTransfer::Pq,
                chroma: ChromaLocation::Left,
            }
        );
        assert_eq!(
            audio(&info.streams[1]).channel_positions,
            [
                P::FrontLeft,
                P::FrontRight,
                P::FrontCentre,
                P::LowFrequency,
                P::SideLeft,
                P::SideRight
            ]
        );
        assert_eq!(audio(&info.streams[2]), &stereo(48_000));
        assert_eq!(info.streams[3].kind, StreamKind::Subtitle);
        let png = video(&info.streams[4]);
        assert_eq!(
            (png.width, png.height, png.raw_pixel_format),
            (
                Some(64),
                Some(64),
                sys::AVPixelFormat::AV_PIX_FMT_RGB24 as i32
            )
        );
        assert_eq!(png.pixel_format, PixelFormat::Other);
    }

    #[test]
    fn a_stream_states_its_chroma_siting() {
        let demuxer = open(CHROMA_CENTRE_MKV).unwrap();
        assert_eq!(
            video(&demuxer.info().streams[0]).colour.chroma,
            ChromaLocation::Centre
        );
    }

    #[test]
    fn an_mpeg_ts_file_starts_late() {
        let demuxer = open(H264_AAC_TS).unwrap();
        let start = demuxer.info().start_time.unwrap();
        assert!(start > millis(1400) && start < millis(1500), "{start:?}");
        let codecs: Vec<_> = demuxer
            .info()
            .streams
            .iter()
            .map(|stream| stream.codec.as_str())
            .collect();
        assert_eq!(codecs, ["h264", "aac"]);
    }

    #[test]
    fn av1_and_flac_are_found() {
        let demuxer = open(AV1_FLAC_MKV).unwrap();
        let streams = &demuxer.info().streams;
        assert_eq!(
            (streams[0].codec.as_str(), streams[1].codec.as_str()),
            ("av1", "flac")
        );
        let av1 = video(&streams[0]);
        assert_eq!((av1.width, av1.height), (Some(320), Some(240)));
        assert_eq!(av1.pixel_format, PixelFormat::Yuv420p);
        assert_eq!(audio(&streams[1]), &stereo(48_000));
    }

    #[test]
    fn garbage_is_invalid_data() {
        assert_eq!(open(&[0_u8; 4096]).err(), Some(FfmpegError::InvalidData));
    }

    #[test]
    fn a_failing_source_reports_its_error() {
        for clip in [H264_AAC_MP4, HEVC10_FEATURES_MKV] {
            assert_eq!(
                open_failing_at(clip, 1000, SourceError::TimedOut).err(),
                Some(FfmpegError::Source(SourceError::TimedOut))
            );
        }
        // Here `avformat_open_input` succeeds and `avformat_find_stream_info` reads past the failure as if the
        // file ended there, returning success.
        assert_eq!(
            open_failing_after(H264_AAC_MP4, 5000, SourceError::TimedOut).err(),
            Some(FfmpegError::Source(SourceError::TimedOut))
        );
    }

    #[test]
    fn interrupt_during_probe_returns_interrupted() {
        crate::init().unwrap();
        let (source, interrupt) = memory(H264_AAC_MP4);
        interrupt.trigger();
        assert_eq!(
            Demuxer::open(source, interrupt).err(),
            Some(FfmpegError::Interrupted)
        );
        assert_eq!(
            open_failing_at(H264_AAC_MP4, 1000, SourceError::Interrupted).err(),
            Some(FfmpegError::Interrupted)
        );
        assert_eq!(
            open_failing_after(H264_AAC_MP4, 5000, SourceError::Interrupted).err(),
            Some(FfmpegError::Interrupted)
        );
    }

    #[test]
    fn an_interrupt_only_ffmpeg_sees_is_reported() {
        /// Reads like `memory` and triggers the shared interrupt in each successful read, still returning the
        /// bytes. FFmpeg probes the MP4 clip from its first read (64 KiB) alone, so no later read stores the
        /// interrupt: only FFmpeg's interrupt callback sees it, and FFmpeg's probing then reports success.
        struct InterruptsOnRead(MemoryRandomAccess, Interrupt);
        impl RandomAccess for InterruptsOnRead {
            fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
                self.0.read_at(offset, buf).inspect(|_| self.1.trigger())
            }
            fn size(&self) -> Option<u64> {
                self.0.size()
            }
        }
        crate::init().unwrap();
        let interrupt = Interrupt::new();
        let source = InterruptsOnRead(
            MemoryRandomAccess::new(H264_AAC_MP4.to_vec(), Interrupt::new()),
            interrupt.clone(),
        );
        assert_eq!(
            Demuxer::open(Box::new(source), interrupt.clone()).err(),
            Some(FfmpegError::Interrupted)
        );
        assert!(interrupt.is_triggered());
    }

    #[test]
    fn more_than_256_streams_is_an_error() {
        // `open` calls `init()` first: the stream limit is noticed by the log callback it installs.
        assert_eq!(
            open(STREAMS_257_MKV).err(),
            Some(FfmpegError::TooManyStreams)
        );
        assert!(open(H264_AAC_MP4).is_ok());
    }

    #[test]
    fn a_custom_channel_order_is_kept() {
        let demuxer = open(CHANNELS_FR_FL_MOV).unwrap();
        assert_eq!(
            audio(&demuxer.info().streams[0]),
            &AudioInfo {
                sample_rate: Some(8000),
                channel_count: 2,
                channel_positions: vec![P::FrontRight, P::FrontLeft],
            }
        );
    }

    #[test]
    fn dsd_and_opus_are_found() {
        let dsd = open(SQUARE_DSF).unwrap();
        let stream = &dsd.info().streams[0];
        assert_eq!(stream.codec, "dsd_lsbf_planar");
        assert_eq!(audio(stream), &stereo(352_800));
        let opus = open(OPUS_OGG).unwrap();
        let stream = &opus.info().streams[0];
        assert_eq!(stream.codec, "opus");
        assert_eq!(
            (audio(stream).sample_rate, audio(stream).channel_count),
            (Some(48_000), 1)
        );
    }

    #[test]
    fn stream_parameters_point_into_each_stream() {
        let demuxer = open(H264_AAC_MP4).unwrap();
        let (parameters, time_base) = demuxer.stream_parameters(1).unwrap();
        // SAFETY: `parameters` points into stream 1 of the demuxer, which is alive.
        let sample_rate = unsafe { (*parameters).sample_rate };
        assert_eq!(sample_rate, 48_000);
        assert_eq!(
            TimeBase::new(time_base.num, time_base.den),
            demuxer.info().streams[1].time_base
        );
        assert!(demuxer.stream_parameters(0).is_some());
        assert!(demuxer.stream_parameters(2).is_none());
    }

    #[test]
    fn an_mp4_reads_every_packet() {
        let mut demuxer = open(H264_AAC_MP4).unwrap();
        let (seen, end) = read(&mut demuxer, 1000);
        assert_eq!(end, Ok(false));
        assert_eq!(read(&mut demuxer, 1000), (Vec::new(), Ok(false)));
        let (video, audio) = (of_stream(&seen, 0), of_stream(&seen, 1));
        assert_eq!((video.len(), audio.len(), seen.len()), (50, 95, 145));
        assert_eq!(
            (
                video[0].pts,
                video[0].dts,
                video[0].duration,
                video[0].keyframe
            ),
            (
                Some(MediaTime::ZERO),
                Some(millis(-80)),
                Some(millis(40)),
                true
            )
        );
        assert_eq!(video.iter().filter(|packet| packet.keyframe).count(), 2);
        assert!(seen.iter().all(|packet| packet.size > 0));
        let samples = |count| MediaTime::from_ticks(count, TimeBase::new(1, 48_000).unwrap());
        assert_eq!(
            (audio[0].pts, audio[0].dts, audio[0].duration),
            (samples(-1024), samples(-1024), samples(1024))
        );
        assert!(audio.iter().all(|packet| packet.keyframe));
    }

    #[test]
    fn matroska_packets_without_dts_or_pts() {
        let mut demuxer = open(HEVC10_FEATURES_MKV).unwrap();
        let mut cover = Packet::new().unwrap();
        assert_eq!(demuxer.read_packet(&mut cover), Ok(true));
        assert_eq!((cover.stream_index(), cover.pts()), (4, None));
        assert_eq!(cover.data(), COVER_PNG);
        let video = next_video(&mut demuxer);
        // The packet holds its own reference to the bytes it shares with the demuxer.
        drop(demuxer);
        assert_eq!(cover.data(), COVER_PNG);
        assert_eq!(
            (video.pts, video.dts, video.duration, video.keyframe),
            (Some(MediaTime::ZERO), None, Some(millis(40)), true)
        );
    }

    #[test]
    fn inactive_streams_are_skipped() {
        let mut demuxer = open(HEVC10_FEATURES_MKV).unwrap();
        demuxer.set_active_streams(&[0, 99]);
        let (seen, end) = read(&mut demuxer, 1000);
        assert_eq!(end, Ok(false));
        assert_eq!(seen.len(), 50);
        assert!(seen.iter().all(|packet| packet.stream == 0));
    }

    #[test]
    fn seeking_lands_on_the_keyframe_before() {
        let mut demuxer = open(H264_AAC_MP4).unwrap();
        demuxer.seek(millis(1500)).unwrap();
        let video = next_video(&mut demuxer);
        assert_eq!((video.pts, video.keyframe), (Some(millis(1000)), true));
    }

    #[test]
    fn seeking_before_the_first_keyframe_lands_on_it() {
        let mut demuxer = open(H264_AAC_TS).unwrap();
        demuxer.seek(MediaTime::ZERO).unwrap();
        let video = next_video(&mut demuxer);
        assert_eq!((video.pts, video.keyframe), (Some(millis(1480)), true));
        // The DSF clip seeks through FFmpeg's generic index, which refuses a target before its first entry
        // (`seek_frame_generic` in `libavformat/seek.c`); `seek` then retries forward.
        for clip in [H264_AAC_MP4, HEVC10_FEATURES_MKV, SQUARE_DSF] {
            let mut demuxer = open(clip).unwrap();
            demuxer.seek(millis(-1000)).unwrap();
            let video = next_video(&mut demuxer);
            assert_eq!((video.pts, video.keyframe), (Some(MediaTime::ZERO), true));
        }
    }

    #[test]
    fn reading_resumes_after_an_interrupt_and_a_seek() {
        let mut demuxer =
            open_failing_after(H264_AAC_MP4, 40_000, SourceError::Interrupted).unwrap();
        let (_, end) = read(&mut demuxer, 1000);
        assert_eq!(end, Err(FfmpegError::Interrupted));
        demuxer.seek(MediaTime::ZERO).unwrap();
        assert_eq!(read(&mut demuxer, 1).1, Ok(true));

        crate::init().unwrap();
        let (source, interrupt) = memory(H264_AAC_MP4);
        let mut demuxer = Demuxer::open(source, interrupt.clone()).unwrap();
        assert_eq!(read(&mut demuxer, 10), (read_mp4_head(10), Ok(true)));
        interrupt.trigger();
        assert_eq!(read(&mut demuxer, 1).1, Err(FfmpegError::Interrupted));
        interrupt.clear();
        demuxer.seek(MediaTime::ZERO).unwrap();
        let (seen, end) = read(&mut demuxer, 1000);
        assert_eq!((seen.len(), end), (145, Ok(false)));
    }

    #[test]
    fn a_failed_read_while_seeking_is_reported() {
        let (mut demuxer, failures, interrupt) = open_with_failing_reads(H264_AAC_TS);
        // MPEG-TS has no index: FFmpeg seeks by reading timestamps across the file.
        failures.store(usize::MAX, Ordering::Relaxed);
        assert_eq!(
            demuxer.seek(millis(2500)),
            Err(FfmpegError::Source(SourceError::TimedOut))
        );
        failures.store(0, Ordering::Relaxed);
        interrupt.trigger();
        assert_eq!(demuxer.seek(millis(2500)), Err(FfmpegError::Interrupted));
        interrupt.clear();
        demuxer.seek(millis(2400)).unwrap();
        let video = next_video(&mut demuxer);
        assert_eq!((video.pts, video.keyframe), (Some(millis(2480)), true));
    }

    #[test]
    fn a_seek_is_not_retried_after_a_failed_read() {
        // One failed read makes FFmpeg's backward search over the MPEG-TS clip fail. A forward retry would then
        // succeed once the source recovered, land after the target and lose the source's error.
        let (mut demuxer, failures, _) = open_with_failing_reads(H264_AAC_TS);
        failures.store(1, Ordering::Relaxed);
        assert_eq!(
            demuxer.seek(millis(2500)),
            Err(FfmpegError::Source(SourceError::TimedOut))
        );
        demuxer.seek(millis(2400)).unwrap();
        let video = next_video(&mut demuxer);
        assert_eq!((video.dts, video.keyframe), (Some(millis(2400)), true));
    }

    #[test]
    fn a_seek_forgets_the_reads_it_failed() {
        // The Matroska demuxer reports success for this seek although every read it makes fails; without clearing
        // what those reads stored, the end of the file would later be reported as `Source(TimedOut)`.
        let (mut demuxer, failures, _) = open_with_failing_reads(HEVC10_FEATURES_MKV);
        failures.store(usize::MAX, Ordering::Relaxed);
        demuxer.seek(MediaTime::ZERO).unwrap();
        failures.store(0, Ordering::Relaxed);
        let (seen, end) = read(&mut demuxer, 1000);
        assert_eq!((seen.len(), end), (211, Ok(false)));
    }

    #[test]
    fn mpeg_ts_seeks_to_a_decoding_time_not_a_keyframe() {
        // MPEG-TS has no index: FFmpeg's binary search lands on the last packet whose decoding time is at or before
        // the target, keyframe or not (`mpegts_get_dts` in `libavformat/mpegts.c` indexes every packet it reads as a
        // keyframe). The clip's second keyframe has decoding time 2.4 s and presentation time 2.48 s.
        let mut demuxer = open(H264_AAC_TS).unwrap();
        demuxer.seek(millis(2400)).unwrap();
        let video = next_video(&mut demuxer);
        assert_eq!(
            (video.pts, video.dts, video.keyframe),
            (Some(millis(2480)), Some(millis(2400)), true)
        );
        demuxer.seek(millis(2500)).unwrap();
        let video = next_video(&mut demuxer);
        assert_eq!((video.dts, video.keyframe), (Some(millis(2480)), false));
    }

    /// The first `count` packets of the MP4 clip.
    fn read_mp4_head(count: usize) -> Vec<Seen> {
        read(&mut open(H264_AAC_MP4).unwrap(), count).0
    }

    #[test]
    fn a_source_that_panics_fails_and_does_not_end_the_file() {
        crate::init().unwrap();
        let panicked = FfmpegError::Source(SourceError::Panicked);
        let open = |clip, limit| {
            let source = PanickingAfter::new(clip, limit);
            Demuxer::open(Box::new(source), Interrupt::new())
        };
        assert_eq!(open(H264_AAC_MP4, 4_096).err(), Some(panicked));
        // FFmpeg probes a transport stream to its end and takes a failed read for it.
        assert_eq!(open(H264_AAC_TS, 70_000).err(), Some(panicked));
        let mut demuxer = open(H264_AAC_MP4, 40_000).unwrap();
        assert_eq!(read(&mut demuxer, 1000).1, Err(panicked));
    }

    #[test]
    fn a_read_error_mid_file_reports_the_source_error() {
        for clip in [H264_AAC_MP4, HEVC10_FEATURES_MKV] {
            let mut demuxer = open_failing_after(clip, 40_000, SourceError::TimedOut).unwrap();
            let (_, end) = read(&mut demuxer, 1000);
            assert_eq!(end, Err(FfmpegError::Source(SourceError::TimedOut)));
            demuxer.seek(MediaTime::ZERO).unwrap();
            assert_eq!(read(&mut demuxer, 1).1, Ok(true));
        }
    }

    #[test]
    fn reading_goes_on_behind_a_hole() {
        // FFmpeg looks for the next MPEG-TS packet in 64 KiB at a time.
        let (before, behind) = H264_AAC_TS.split_at(188 * 200);
        let clip = [before, &vec![0; 300_000], behind].concat();
        let (seen, end) = read(&mut open(&clip).unwrap(), 1000);
        assert_eq!(end, Ok(false));
        // At most a picture and a block of sound at its edges are lost, of 145 packets.
        assert!((130..=145).contains(&seen.len()));
    }

    #[test]
    fn a_truncated_file_ends_without_panicking() {
        let half = &HEVC10_FEATURES_MKV[..HEVC10_FEATURES_MKV.len() / 2];
        let mut demuxer = open(half).unwrap();
        let (seen, end) = read(&mut demuxer, 1000);
        assert_ne!(end, Ok(true));
        assert!(!seen.is_empty());
    }

    #[test]
    fn an_unsized_source_still_demuxes() {
        crate::init().unwrap();
        let source = Unsized::new(H264_AAC_TS);
        let mut demuxer = Demuxer::open(Box::new(source), Interrupt::new()).unwrap();
        let (seen, end) = read(&mut demuxer, 1000);
        assert_eq!((seen.len(), end), (145, Ok(false)));
        assert_eq!(seen, read(&mut open(H264_AAC_TS).unwrap(), 1000).0);
    }

    #[test]
    fn c_bytes_stop_at_the_nul_or_the_limit() {
        // SAFETY: the literals are NUL-terminated.
        unsafe {
            assert_eq!(c_bytes(c"title".as_ptr(), 3), b"tit");
            assert_eq!(c_bytes(c"title".as_ptr(), 100), b"title");
            assert_eq!(c_bytes(c"".as_ptr(), 100), b"");
        }
    }

    #[test]
    fn a_demuxer_is_freed() {
        let start = live::count();
        let demuxer = open(H264_AAC_MP4).unwrap();
        assert!(live::count() > start);
        drop(demuxer);
        assert_eq!(live::count(), start);
        assert!(open(&[0_u8; 4096]).is_err());
        assert_eq!(live::count(), start);
        assert!(open(STREAMS_257_MKV).is_err());
        assert_eq!(live::count(), start);
        assert!(open_failing_after(H264_AAC_MP4, 5000, SourceError::TimedOut).is_err());
        assert_eq!(live::count(), start);
    }

    #[test]
    fn demuxer_is_send() {
        /// `check` resolves only while `Demuxer` is not `Sync`: if it were, both impls would apply.
        trait NotSync<A> {
            fn check() {}
        }
        impl<T: ?Sized> NotSync<()> for T {}
        impl<T: ?Sized + Sync> NotSync<u8> for T {}
        <Demuxer as NotSync<_>>::check();
        let demuxer = open(H264_AAC_MP4).unwrap();
        let streams = std::thread::spawn(move || demuxer.info().streams.len())
            .join()
            .unwrap();
        assert_eq!(streams, 2);
    }
}
