//! Decoders: FFmpeg's codec context, opened from a demuxer's stream and fed packets, giving frames.

use std::ffi::{CStr, c_int};
use std::num::NonZeroU32;
use std::ptr::{self, NonNull};

use ffmpeg_sys_next as sys;
use koma_core::TimeBase;

use crate::FfmpegError;
use crate::decode::{ReceiveOutcome, SendOutcome, receive_outcome, send_outcome, thread_count};
use crate::error::check;
use crate::ffi::demux::Demuxer;
use crate::ffi::frame::{AudioFrame, Frame, VideoFrame};
use crate::ffi::packet::Packet;
use crate::guard::{non_null, present};
use crate::live;

const VIDEO: c_int = sys::AVMediaType::AVMEDIA_TYPE_VIDEO as c_int;
const AUDIO: c_int = sys::AVMediaType::AVMEDIA_TYPE_AUDIO as c_int;

/// The `thread_count` of an audio decoder: one, FFmpeg's default. Audio decodes quickly on one thread, and frame
/// threads (FLAC has them) would only delay the first frame.
const AUDIO_THREADS: c_int = 1;

/// An open software decoder (FFmpeg's codec context), the part every kind of decoder shares. It holds a copy of its
/// stream's codec parameters, so it does not borrow the demuxer. Dropping it frees the context.
pub(crate) struct Decoder {
    context: NonNull<sys::AVCodecContext>,
    /// The decoder's name, such as "h264".
    name: &'static CStr,
    /// The stream's time base, which the decoder's `pkt_timebase` and its frames' timestamps use.
    time_base: Option<TimeBase>,
}

// SAFETY: a `Decoder` owns its codec context and everything it reaches (a copy of the codec parameters, the decoder's
// private state, its buffer pools and its worker threads, which FFmpeg starts and joins itself), and nothing else holds
// the pointer. FFmpeg ties none of it to the thread that opened it, so it can move to another thread (the decode
// thread). `name` is a static string. `Decoder` stays `!Sync` (its raw pointer makes it so, and nothing implements
// `Sync`): a codec context is not safe for concurrent use.
unsafe impl Send for Decoder {}

impl Decoder {
    /// Opens a software decoder for stream `stream` of `demuxer`, which must be a video stream when `video` is true
    /// and an audio stream otherwise, with `threads` as FFmpeg's `thread_count` (0: FFmpeg picks). It never creates a
    /// hardware device.
    ///
    /// # Errors
    /// `FfmpegError::Ffmpeg` with `AVERROR(EINVAL)` when the file has no such stream or it is of the other kind;
    /// [`FfmpegError::UnsupportedCodec`] when the build has no decoder for its codec; [`FfmpegError::OutOfMemory`] or
    /// another error when FFmpeg cannot open the decoder.
    pub(crate) fn open(
        demuxer: &Demuxer,
        stream: usize,
        video: bool,
        threads: c_int,
    ) -> Result<Decoder, FfmpegError> {
        let wanted = if video { VIDEO } else { AUDIO };
        demuxer
            .stream_parameters(stream)
            // SAFETY: the parameters belong to the demuxer, which `demuxer` keeps alive.
            .filter(|&(parameters, _)| unsafe { media_type(parameters) } == wanted)
            .ok_or(FfmpegError::Ffmpeg {
                code: sys::AVERROR(sys::EINVAL),
            })
            .and_then(|(parameters, time_base)| {
                // SAFETY: as above; demuxers set `codec_id` from FFmpeg's own tables, so it is a valid `AVCodecID`.
                // `avcodec_find_decoder` returns a static decoder (FFmpeg lists `libdav1d` before its native AV1
                // decoder, which needs hardware, `libavcodec/allcodecs.c`) or null.
                present(
                    unsafe { sys::avcodec_find_decoder((*parameters).codec_id) },
                    FfmpegError::UnsupportedCodec,
                )
                .and_then(|codec| Decoder::alloc(codec, time_base))
                .and_then(|decoder| {
                    // SAFETY: the decoder was just allocated for `codec` and is not open; `parameters` is valid as
                    // above.
                    unsafe { decoder.start(parameters, time_base, threads) }
                })
            })
    }

    /// A codec context for `codec`, not opened yet, whose frames use `time_base`.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when the allocation fails.
    fn alloc(
        codec: NonNull<sys::AVCodec>,
        time_base: sys::AVRational,
    ) -> Result<Decoder, FfmpegError> {
        // SAFETY: `codec` is a static decoder; `avcodec_alloc_context3` returns a context with its defaults, or null.
        non_null(unsafe { sys::avcodec_alloc_context3(codec.as_ptr()) }).map(|context| {
            live::opened();
            Decoder {
                context,
                // SAFETY: a decoder's name is a static NUL-terminated string.
                name: unsafe { CStr::from_ptr((*codec.as_ptr()).name) },
                time_base: TimeBase::new(time_base.num, time_base.den),
            }
        })
    }

    /// Copies the stream's codec parameters into the context, sets the packet time base and the thread count, and
    /// opens the decoder (`avcodec_open2`, with the codec it was allocated for).
    ///
    /// # Safety
    /// The decoder was just allocated by [`Decoder::alloc`] and is not open; `parameters` is valid for reads.
    unsafe fn start(
        self,
        parameters: *const sys::AVCodecParameters,
        time_base: sys::AVRational,
        threads: c_int,
    ) -> Result<Decoder, FfmpegError> {
        let context = self.context.as_ptr();
        // SAFETY: the caller's contract; the copy fails only when an allocation does.
        check(unsafe { sys::avcodec_parameters_to_context(context, parameters) })
            .and_then(|_| {
                // SAFETY: the caller's contract; the context is not open, so its settings may be written. No options
                // are given, and the codec is the one the context was allocated for (`ptr::null` would pick it too).
                unsafe {
                    (*context).pkt_timebase = time_base;
                    (*context).thread_count = threads;
                    check(sys::avcodec_open2(
                        context,
                        (*context).codec,
                        ptr::null_mut(),
                    ))
                }
            })
            .map(|_| self)
    }

    /// The decoder's name, such as "h264" or "libdav1d".
    pub(crate) fn name(&self) -> &str {
        self.name.to_str().unwrap_or_default()
    }

    /// Sends `packet` (`avcodec_send_packet`); returns FFmpeg's code.
    pub(crate) fn send(&mut self, packet: &Packet) -> c_int {
        // SAFETY: the context is open and `&mut self` means nothing else uses it; FFmpeg takes its own reference to
        // the packet's data and only reads the packet.
        unsafe { sys::avcodec_send_packet(self.context.as_ptr(), packet.as_ptr()) }
    }

    /// Sends the end of the stream (a null packet), after which the decoder gives the frames it holds; returns
    /// FFmpeg's code.
    pub(crate) fn send_end(&mut self) -> c_int {
        // SAFETY: the context is open and `&mut self` means nothing else uses it; a null packet starts draining.
        unsafe { sys::avcodec_send_packet(self.context.as_ptr(), ptr::null()) }
    }

    /// Receives the next frame into `frame` (`avcodec_receive_frame`, which first releases what `frame` held,
    /// returning its buffers to the pool they came from) and records the decoder's time base on it; returns FFmpeg's
    /// code.
    pub(crate) fn receive(&mut self, frame: &mut Frame) -> c_int {
        frame.set_time_base(self.time_base);
        // SAFETY: the context is open and `frame` is a live frame; the `&mut` borrows mean nothing else uses either.
        unsafe { sys::avcodec_receive_frame(self.context.as_ptr(), frame.as_mut_ptr()) }
    }

    /// Drops every packet and frame the decoder holds and ends draining (`avcodec_flush_buffers`), so decoding starts
    /// afresh after a seek.
    pub(crate) fn flush(&mut self) {
        // SAFETY: the context is open and `&mut self` means nothing else uses it.
        unsafe { sys::avcodec_flush_buffers(self.context.as_ptr()) };
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let mut context = self.context.as_ptr();
        // SAFETY: the context came from `avcodec_alloc_context3` and nothing else holds it; `avcodec_free_context`
        // closes it if it is open (joining its worker threads), then frees it.
        unsafe { sys::avcodec_free_context(&raw mut context) };
        live::closed();
    }
}

/// The media type of `parameters`, read as a plain integer like the other enum fields.
///
/// # Safety
/// `parameters` is valid for reads.
unsafe fn media_type(parameters: *const sys::AVCodecParameters) -> c_int {
    // SAFETY: the caller's contract; any 32 bits are a valid `c_int`.
    unsafe {
        ptr::addr_of!((*parameters).codec_type)
            .cast::<c_int>()
            .read()
    }
}

/// A software video decoder for one stream. It copies the stream's codec parameters when it is opened, so it does not
/// borrow the [`Demuxer`] and can move to its own thread; it never uses hardware decoding.
///
/// Decoding follows FFmpeg's send and receive model: send packets with [`send_packet`](VideoDecoder::send_packet)
/// until it reports [`SendOutcome::Full`], then receive frames with [`receive_frame`](VideoDecoder::receive_frame)
/// until [`ReceiveOutcome::NeedsInput`], and send the packet that did not fit again. At the end of the file,
/// [`send_end_of_stream`](VideoDecoder::send_end_of_stream) and receive until [`ReceiveOutcome::EndOfStream`]; after a
/// seek, [`flush`](VideoDecoder::flush).
///
/// A `VideoDecoder` can move to another thread but cannot be shared between threads.
pub struct VideoDecoder {
    decoder: Decoder,
}

impl VideoDecoder {
    /// Opens a decoder for the video stream `stream` (an index into [`MediaInfo::streams`](crate::MediaInfo::streams))
    /// of `demuxer`. `threads` is the number of decoding threads; `None` lets FFmpeg pick one from the number of
    /// processors. AV1 decodes through `libdav1d`.
    ///
    /// # Errors
    /// [`FfmpegError::Ffmpeg`] with `AVERROR(EINVAL)` when the file has no stream `stream` or it is not a video
    /// stream; [`FfmpegError::UnsupportedCodec`] when the build has no decoder for its codec;
    /// [`FfmpegError::OutOfMemory`] or another error when FFmpeg cannot open the decoder.
    pub fn open(
        demuxer: &Demuxer,
        stream: usize,
        threads: Option<NonZeroU32>,
    ) -> Result<VideoDecoder, FfmpegError> {
        Decoder::open(demuxer, stream, true, thread_count(threads))
            .map(|decoder| VideoDecoder { decoder })
    }

    /// The name of FFmpeg's decoder, such as "h264", "hevc" or "libdav1d".
    #[must_use]
    pub fn decoder_name(&self) -> &str {
        self.decoder.name()
    }

    /// Sends a packet of the decoder's stream. [`SendOutcome::Full`] means the decoder did not take it: receive frames
    /// first, then send it again. An empty packet (one never filled) ends the stream like
    /// [`send_end_of_stream`](VideoDecoder::send_end_of_stream).
    ///
    /// # Errors
    /// [`FfmpegError::InvalidData`] or another error for data the decoder cannot use; `FfmpegError::Ffmpeg` with
    /// `AVERROR_EOF` after the end of the stream was sent, until [`flush`](VideoDecoder::flush).
    pub fn send_packet(&mut self, packet: &Packet) -> Result<SendOutcome, FfmpegError> {
        send_outcome(self.decoder.send(packet))
    }

    /// Tells the decoder that no packet follows, so it gives the frames it still holds; receive them until
    /// [`ReceiveOutcome::EndOfStream`].
    ///
    /// # Errors
    /// `FfmpegError::Ffmpeg` with `AVERROR_EOF` when the end was already sent (until [`flush`](VideoDecoder::flush)).
    pub fn send_end_of_stream(&mut self) -> Result<(), FfmpegError> {
        check(self.decoder.send_end()).map(|_| ())
    }

    /// Receives the next decoded picture into `frame`, releasing the picture it held. `frame` holds a picture only
    /// after [`ReceiveOutcome::Frame`].
    ///
    /// # Errors
    /// [`FfmpegError::InvalidData`] or another error when decoding failed; decoding can go on with the next frame or
    /// packet.
    pub fn receive_frame(&mut self, frame: &mut VideoFrame) -> Result<ReceiveOutcome, FfmpegError> {
        receive_outcome(self.decoder.receive(frame.frame_mut()))
    }

    /// Drops every packet and frame the decoder holds, so the next frame comes from the next packet sent. Call it after
    /// each [`Demuxer::seek`] and to decode again after the end of the stream.
    pub fn flush(&mut self) {
        self.decoder.flush();
    }
}

/// A software audio decoder for one stream. It copies the stream's codec parameters when it is opened, so it does not
/// borrow the [`Demuxer`] and can move to its own thread. It decodes on one thread.
///
/// Decoding follows the same send and receive model as [`VideoDecoder`]: send packets with
/// [`send_packet`](AudioDecoder::send_packet) until it reports [`SendOutcome::Full`], then receive frames with
/// [`receive_frame`](AudioDecoder::receive_frame) until [`ReceiveOutcome::NeedsInput`], and send the packet that did
/// not fit again. At the end of the file, [`send_end_of_stream`](AudioDecoder::send_end_of_stream) and receive until
/// [`ReceiveOutcome::EndOfStream`]; after a seek, [`flush`](AudioDecoder::flush).
///
/// An `AudioDecoder` can move to another thread but cannot be shared between threads.
pub struct AudioDecoder {
    decoder: Decoder,
}

impl AudioDecoder {
    /// Opens a decoder for the audio stream `stream` (an index into [`MediaInfo::streams`](crate::MediaInfo::streams))
    /// of `demuxer`. DSD decodes to 32-bit float PCM.
    ///
    /// # Errors
    /// [`FfmpegError::Ffmpeg`] with `AVERROR(EINVAL)` when the file has no stream `stream` or it is not an audio
    /// stream; [`FfmpegError::UnsupportedCodec`] when the build has no decoder for its codec;
    /// [`FfmpegError::OutOfMemory`] or another error when FFmpeg cannot open the decoder.
    pub fn open(demuxer: &Demuxer, stream: usize) -> Result<AudioDecoder, FfmpegError> {
        Decoder::open(demuxer, stream, false, AUDIO_THREADS).map(|decoder| AudioDecoder { decoder })
    }

    /// The name of FFmpeg's decoder, such as "aac", "flac" or "opus".
    #[must_use]
    pub fn decoder_name(&self) -> &str {
        self.decoder.name()
    }

    /// Sends a packet of the decoder's stream. [`SendOutcome::Full`] means the decoder did not take it: receive frames
    /// first, then send it again. An empty packet (one never filled) ends the stream like
    /// [`send_end_of_stream`](AudioDecoder::send_end_of_stream).
    ///
    /// # Errors
    /// [`FfmpegError::InvalidData`] or another error for data the decoder cannot use; `FfmpegError::Ffmpeg` with
    /// `AVERROR_EOF` after the end of the stream was sent, until [`flush`](AudioDecoder::flush).
    pub fn send_packet(&mut self, packet: &Packet) -> Result<SendOutcome, FfmpegError> {
        send_outcome(self.decoder.send(packet))
    }

    /// Tells the decoder that no packet follows, so it gives the frames it still holds; receive them until
    /// [`ReceiveOutcome::EndOfStream`].
    ///
    /// # Errors
    /// `FfmpegError::Ffmpeg` with `AVERROR_EOF` when the end was already sent (until [`flush`](AudioDecoder::flush)).
    pub fn send_end_of_stream(&mut self) -> Result<(), FfmpegError> {
        check(self.decoder.send_end()).map(|_| ())
    }

    /// Receives the next decoded samples into `frame`, releasing the samples it held. `frame` holds samples only
    /// after [`ReceiveOutcome::Frame`].
    ///
    /// # Errors
    /// [`FfmpegError::InvalidData`] or another error when decoding failed; decoding can go on with the next frame or
    /// packet.
    pub fn receive_frame(&mut self, frame: &mut AudioFrame) -> Result<ReceiveOutcome, FfmpegError> {
        receive_outcome(self.decoder.receive(frame.frame_mut()))
    }

    /// Drops every packet and frame the decoder holds, so the next frame comes from the next packet sent. Call it after
    /// each [`Demuxer::seek`] and to decode again after the end of the stream.
    pub fn flush(&mut self) {
        self.decoder.flush();
    }
}

#[cfg(test)]
mod tests {
    use std::iter;

    use koma_core::MediaTime;

    use super::*;
    use crate::test_media::{
        AV1_FLAC_MKV, H264_AAC_MP4, HEVC10_FEATURES_MKV, MAX_FRAMES, MAX_PACKETS, memory,
    };

    /// Opens `bytes` after `init()` with only stream `stream` active.
    fn open_demuxer(bytes: &[u8], stream: usize) -> Demuxer {
        crate::init().unwrap();
        let (source, interrupt) = memory(bytes);
        let mut demuxer = Demuxer::open(source, interrupt).unwrap();
        demuxer.set_active_streams(&[stream]);
        demuxer
    }

    fn millis(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    /// What a test notes of a frame.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Seen {
        pts: Option<MediaTime>,
        keyframe: bool,
        width: u32,
        height: u32,
    }

    impl Seen {
        fn of(frame: &VideoFrame) -> Seen {
            Seen {
                pts: frame.pts(),
                keyframe: frame.is_keyframe(),
                width: frame.width(),
                height: frame.height(),
            }
        }
    }

    /// The frames decoded and the number of errors met.
    #[derive(Debug, Default)]
    struct Decoded {
        frames: Vec<Seen>,
        errors: usize,
    }

    /// Receives frames until the decoder gives something else (at most [`MAX_FRAMES`]); an error counts and ends the
    /// round like `NeedsInput`.
    fn receive(
        decoder: &mut VideoDecoder,
        frame: &mut VideoFrame,
        out: &mut Decoded,
    ) -> ReceiveOutcome {
        iter::repeat_with(|| {
            let result = decoder.receive_frame(frame);
            out.errors += usize::from(result.is_err());
            let outcome = result.unwrap_or(ReceiveOutcome::NeedsInput);
            if outcome == ReceiveOutcome::Frame {
                out.frames.push(Seen::of(frame));
            }
            outcome
        })
        .take(MAX_FRAMES)
        .find(|outcome| *outcome != ReceiveOutcome::Frame)
        .unwrap()
    }

    /// Reads and decodes until at least `limit` frames were received or the file ended; frames are received only when
    /// the decoder is full (so `Full` is met) and at the end. A packet the decoder refuses counts as an error and is
    /// dropped; a read error ends the file. Fails after [`MAX_PACKETS`] packets without the end, or when the decoder stays
    /// full for [`MAX_FRAMES`] tries.
    fn decode(demuxer: &mut Demuxer, decoder: &mut VideoDecoder, limit: usize) -> Decoded {
        let mut packet = Packet::new().unwrap();
        let mut frame = VideoFrame::new().unwrap();
        let mut out = Decoded::default();
        let mut packets = 0;
        while out.frames.len() < limit {
            packets += 1;
            assert!(
                packets <= MAX_PACKETS,
                "no end within {MAX_PACKETS} packets"
            );
            if !demuxer.read_packet(&mut packet).unwrap_or(false) {
                decoder.send_end_of_stream().unwrap();
                assert_eq!(
                    receive(decoder, &mut frame, &mut out),
                    ReceiveOutcome::EndOfStream
                );
                break;
            }
            let mut tries = 0;
            loop {
                tries += 1;
                assert!(tries <= MAX_FRAMES, "packet refused {MAX_FRAMES} times");
                let result = decoder.send_packet(&packet);
                out.errors += usize::from(result.is_err());
                if result.unwrap_or(SendOutcome::Accepted) == SendOutcome::Accepted {
                    break;
                }
                receive(decoder, &mut frame, &mut out);
            }
        }
        out
    }

    /// Decodes every frame of the video stream `stream` of `clip` with `threads`; returns the decoder's name too.
    fn decode_clip(clip: &[u8], stream: usize, threads: Option<NonZeroU32>) -> (String, Decoded) {
        let mut demuxer = open_demuxer(clip, stream);
        let mut decoder = VideoDecoder::open(&demuxer, stream, threads).unwrap();
        let out = decode(&mut demuxer, &mut decoder, usize::MAX);
        (decoder.decoder_name().to_owned(), out)
    }

    /// Decodes every frame of the video stream `stream` of `clip`, FFmpeg picking the threads.
    fn decode_all(clip: &[u8], stream: usize) -> (String, Decoded) {
        decode_clip(clip, stream, None)
    }

    /// Whether every frame's time is later than the one before.
    fn increasing(frames: &[Seen]) -> bool {
        frames.windows(2).all(|pair| pair[0].pts < pair[1].pts)
    }

    #[test]
    fn h264_decodes_every_frame() {
        let (name, out) = decode_all(H264_AAC_MP4, 0);
        assert_eq!(name, "h264");
        assert_eq!((out.frames.len(), out.errors), (50, 0));
        assert!(
            out.frames
                .iter()
                .all(|frame| (frame.width, frame.height) == (320, 240))
        );
        assert_eq!(out.frames[0].pts, Some(MediaTime::ZERO));
        assert!(out.frames[0].keyframe);
        assert_eq!(out.frames[49].pts, Some(millis(1960)));
        assert_eq!(out.frames.iter().filter(|frame| frame.keyframe).count(), 2);
        assert!(increasing(&out.frames));
    }

    #[test]
    fn hevc_main10_decodes() {
        let (name, out) = decode_all(HEVC10_FEATURES_MKV, 0);
        assert_eq!(name, "hevc");
        assert_eq!((out.frames.len(), out.errors), (50, 0));
        assert!(increasing(&out.frames));
    }

    #[test]
    fn av1_decodes_with_libdav1d() {
        let (name, out) = decode_all(AV1_FLAC_MKV, 0);
        assert_eq!(name, "libdav1d");
        assert_eq!((out.frames.len(), out.errors), (25, 0));
        assert!(increasing(&out.frames));
    }

    #[test]
    fn threads_are_accepted() {
        let (_, out) = decode_clip(H264_AAC_MP4, 0, NonZeroU32::new(2));
        assert_eq!((out.frames.len(), out.errors), (50, 0));
        assert!(increasing(&out.frames));
    }

    #[test]
    fn flush_after_seek_drops_old_frames() {
        let mut demuxer = open_demuxer(H264_AAC_MP4, 0);
        let mut decoder = VideoDecoder::open(&demuxer, 0, None).unwrap();
        let before = decode(&mut demuxer, &mut decoder, 10);
        assert!(before.frames.len() >= 10);
        assert!(
            before
                .frames
                .iter()
                .all(|frame| frame.pts < Some(millis(1000)))
        );
        demuxer.seek(millis(1500)).unwrap();
        decoder.flush();
        let after = decode(&mut demuxer, &mut decoder, 1);
        assert_eq!(after.frames[0].pts, Some(millis(1000)));
        assert!(after.frames[0].keyframe);
        assert!(increasing(&after.frames));
    }

    #[test]
    fn a_damaged_clip_still_decodes_its_first_gop() {
        let mut damaged = H264_AAC_MP4.to_vec();
        let at = damaged.len() * 60 / 100;
        damaged[at..at + 64].fill(0xFF);
        let (_, out) = decode_all(&damaged, 0);
        assert_eq!(out.frames.len(), 50);
    }

    #[test]
    fn wrong_streams_are_refused() {
        let demuxer = open_demuxer(H264_AAC_MP4, 0);
        let invalid = Some(FfmpegError::Ffmpeg {
            code: sys::AVERROR(sys::EINVAL),
        });
        assert_eq!(VideoDecoder::open(&demuxer, 1, None).err(), invalid);
        assert_eq!(VideoDecoder::open(&demuxer, 9, None).err(), invalid);
    }

    #[test]
    fn audio_decoders_open_only_audio_streams() {
        let demuxer = open_demuxer(H264_AAC_MP4, 1);
        let decoder = Decoder::open(&demuxer, 1, false, 0).unwrap();
        assert_eq!(decoder.name(), "aac");
        assert_eq!(
            Decoder::open(&demuxer, 0, false, 0).err(),
            Some(FfmpegError::Ffmpeg {
                code: sys::AVERROR(sys::EINVAL)
            })
        );
    }

    #[test]
    fn decoders_and_frames_are_freed() {
        let start = live::count();
        let mut demuxer = open_demuxer(H264_AAC_MP4, 0);
        let opened = live::count();
        let mut decoder = VideoDecoder::open(&demuxer, 0, None).unwrap();
        assert_eq!(live::count(), opened + 1);
        let out = decode(&mut demuxer, &mut decoder, 5);
        assert!(out.frames.len() >= 5);
        assert_eq!(live::count(), opened + 1);
        drop(decoder);
        assert_eq!(live::count(), opened);
        let frame = VideoFrame::new().unwrap();
        assert_eq!(live::count(), opened + 1);
        drop(frame);
        assert_eq!(live::count(), opened);
        assert!(VideoDecoder::open(&demuxer, 1, None).is_err());
        assert_eq!(live::count(), opened);
        drop(demuxer);
        assert_eq!(live::count(), start);
    }

    #[test]
    fn audio_decoders_and_frames_are_freed() {
        let start = live::count();
        let mut demuxer = open_demuxer(H264_AAC_MP4, 1);
        let opened = live::count();
        let mut decoder = AudioDecoder::open(&demuxer, 1).unwrap();
        assert_eq!(decoder.decoder_name(), "aac");
        assert_eq!(live::count(), opened + 1);
        let mut packet = Packet::new().unwrap();
        let mut frame = AudioFrame::new().unwrap();
        assert_eq!(live::count(), opened + 3);
        let mut frames = 0;
        while frames < 5 && demuxer.read_packet(&mut packet).unwrap() {
            assert_eq!(decoder.send_packet(&packet), Ok(SendOutcome::Accepted));
            frames += iter::repeat_with(|| decoder.receive_frame(&mut frame))
                .take(MAX_FRAMES)
                .take_while(|outcome| *outcome == Ok(ReceiveOutcome::Frame))
                .count();
        }
        assert!(frames >= 5);
        decoder.send_end_of_stream().unwrap();
        assert_eq!(
            iter::repeat_with(|| decoder.receive_frame(&mut frame))
                .take(MAX_FRAMES)
                .find(|outcome| *outcome != Ok(ReceiveOutcome::Frame)),
            Some(Ok(ReceiveOutcome::EndOfStream))
        );
        assert!(decoder.send_packet(&packet).is_err());
        decoder.flush();
        assert_eq!(decoder.send_packet(&packet), Ok(SendOutcome::Accepted));
        assert_eq!(live::count(), opened + 3);
        drop((packet, frame));
        assert_eq!(live::count(), opened + 1);
        drop(decoder);
        assert_eq!(live::count(), opened);
        assert_eq!(
            AudioDecoder::open(&demuxer, 0).err(),
            Some(FfmpegError::Ffmpeg {
                code: sys::AVERROR(sys::EINVAL)
            })
        );
        assert_eq!(live::count(), opened);
        drop(demuxer);
        assert_eq!(live::count(), start);
    }

    #[test]
    fn decoder_and_frame_are_send() {
        /// `check` resolves only while `T` is not `Sync`: if it were, both impls would apply.
        trait NotSync<A> {
            fn check() {}
        }
        impl<T: ?Sized> NotSync<()> for T {}
        impl<T: ?Sized + Sync> NotSync<u8> for T {}
        fn send<T: Send>() {}
        <VideoDecoder as NotSync<_>>::check();
        <VideoFrame as NotSync<_>>::check();
        <AudioDecoder as NotSync<_>>::check();
        <AudioFrame as NotSync<_>>::check();
        send::<AudioDecoder>();
        send::<AudioFrame>();
        let mut demuxer = open_demuxer(H264_AAC_MP4, 0);
        let mut decoder = VideoDecoder::open(&demuxer, 0, None).unwrap();
        let mut packet = Packet::new().unwrap();
        assert!(demuxer.read_packet(&mut packet).unwrap());
        let mut frame = VideoFrame::new().unwrap();
        let (outcome, frame) = std::thread::spawn(move || {
            assert_eq!(decoder.send_packet(&packet), Ok(SendOutcome::Accepted));
            decoder.send_end_of_stream().unwrap();
            (decoder.receive_frame(&mut frame), frame)
        })
        .join()
        .unwrap();
        assert_eq!(outcome, Ok(ReceiveOutcome::Frame));
        assert_eq!((frame.width(), frame.pts()), (320, Some(MediaTime::ZERO)));
    }
}
