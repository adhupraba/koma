//! Opens arbitrary bytes as a media file, reads its attachments and codec headers, then reads at most 10,000 packets
//! and feeds each video and audio stream's decoder until it has given 8 frames, and each subtitle stream's decoder
//! until it has given 8 subtitles, then drains the video and audio decoders. A crash here becomes a regression test in
//! `koma-ffmpeg` (docs/testing/strategy.md).
#![no_main]

use std::num::NonZeroU32;

use koma_core::Interrupt;
use koma_core::fakes::MemoryRandomAccess;
use koma_ffmpeg::{
    AudioDecoder, AudioFrame, Demuxer, Packet, ReceiveOutcome, SendOutcome, StreamKind, Subtitle,
    SubtitleDecoder, SubtitleRect, VideoDecoder, VideoFrame,
};
use libfuzzer_sys::fuzz_target;

/// The most packets one input reads.
const MAX_PACKETS: usize = 10_000;
/// The frames or subtitles each decoder gives before it is fed no more.
const MAX_FRAMES: usize = 8;
/// Room for the interleaved samples of one audio frame; a larger frame is converted in part.
const SAMPLES: usize = 64 * 1024;

enum Decoder {
    Video(VideoDecoder),
    Audio(AudioDecoder),
}

/// A stream's decoder and the frames it has given so far.
struct Stream {
    decoder: Decoder,
    frames: usize,
}

/// A subtitle stream's decoder and the subtitles it has given so far.
struct SubtitleStream {
    decoder: SubtitleDecoder,
    subtitles: usize,
}

/// The frames every decoder fills, and the scratch buffer for converted samples.
struct Frames {
    video: VideoFrame,
    audio: AudioFrame,
    samples: Vec<f32>,
}

fuzz_target!(|data: &[u8]| {
    assert!(
        koma_ffmpeg::init().is_ok(),
        "the FFmpeg build must match the headers"
    );
    let interrupt = Interrupt::new();
    let source = MemoryRandomAccess::new(data.to_vec(), interrupt.clone());
    let Ok(mut demuxer) = Demuxer::open(Box::new(source), interrupt) else {
        return;
    };
    read_headers(&demuxer);
    let mut streams = decoders(&demuxer);
    let mut subtitles = subtitle_decoders(&demuxer);
    let (Ok(mut packet), Ok(video), Ok(audio)) =
        (Packet::new(), VideoFrame::new(), AudioFrame::new())
    else {
        return;
    };
    let mut frames = Frames {
        video,
        audio,
        samples: vec![0.0; SAMPLES],
    };
    for _ in 0..MAX_PACKETS {
        match demuxer.read_packet(&mut packet) {
            Ok(true) => {
                if let Some(Some(stream)) = streams.get_mut(packet.stream_index()) {
                    feed(stream, &packet, &mut frames);
                }
                if let Some(Some(stream)) = subtitles.get_mut(packet.stream_index()) {
                    decode_subtitle(stream, &packet);
                }
            }
            Ok(false) | Err(_) => break,
        }
    }
    for stream in streams.iter_mut().flatten() {
        let ended = match &mut stream.decoder {
            Decoder::Video(decoder) => decoder.send_end_of_stream(),
            Decoder::Audio(decoder) => decoder.send_end_of_stream(),
        };
        if ended.is_ok() {
            drain(stream, &mut frames);
        }
    }
});

/// Reads every attachment and every stream's codec header, touching their first and last bytes.
fn read_headers(demuxer: &Demuxer) {
    for attachment in demuxer.attachments() {
        std::hint::black_box((attachment.name, attachment.mime));
        std::hint::black_box((attachment.data.first(), attachment.data.last()));
    }
    for stream in &demuxer.info().streams {
        let header = demuxer.codec_private(stream.index);
        std::hint::black_box((header.first(), header.last()));
    }
}

/// A single-threaded decoder for each video and audio stream FFmpeg can decode, by stream index.
fn decoders(demuxer: &Demuxer) -> Vec<Option<Stream>> {
    demuxer
        .info()
        .streams
        .iter()
        .map(|info| {
            let decoder = match info.kind {
                StreamKind::Video(_) => {
                    VideoDecoder::open(demuxer, info.index, Some(NonZeroU32::MIN))
                        .ok()
                        .map(Decoder::Video)
                }
                StreamKind::Audio(_) => AudioDecoder::open(demuxer, info.index)
                    .ok()
                    .map(Decoder::Audio),
                _ => None,
            };
            decoder.map(|decoder| Stream { decoder, frames: 0 })
        })
        .collect()
}

/// A decoder for each subtitle stream FFmpeg can decode, by stream index.
fn subtitle_decoders(demuxer: &Demuxer) -> Vec<Option<SubtitleStream>> {
    demuxer
        .info()
        .streams
        .iter()
        .map(|info| {
            let decoder = match info.kind {
                StreamKind::Subtitle => SubtitleDecoder::open(demuxer, info.index).ok(),
                _ => None,
            };
            decoder.map(|decoder| {
                std::hint::black_box(decoder.subtitle_header().last());
                SubtitleStream {
                    decoder,
                    subtitles: 0,
                }
            })
        })
        .collect()
}

/// Decodes `packet` while the stream has given fewer than [`MAX_FRAMES`] subtitles, and reads what it gave.
fn decode_subtitle(stream: &mut SubtitleStream, packet: &Packet) {
    if stream.subtitles < MAX_FRAMES
        && let Ok(Some(subtitle)) = stream.decoder.decode(packet)
    {
        read_subtitle(&subtitle);
        std::hint::black_box(stream.decoder.frame_size());
        stream.subtitles += 1;
    }
}

/// Reads a subtitle's times and every rectangle, touching the first and last byte of its line or of its indices and
/// palette.
fn read_subtitle(subtitle: &Subtitle) {
    std::hint::black_box((
        subtitle.pts(),
        subtitle.start_offset(),
        subtitle.end_offset(),
    ));
    for rect in subtitle.rects() {
        match rect {
            SubtitleRect::Ass(line) => {
                std::hint::black_box((line.first(), line.last()));
            }
            SubtitleRect::Bitmap(bitmap) => {
                std::hint::black_box((bitmap.indices.first(), bitmap.indices.last()));
                std::hint::black_box((bitmap.palette.first(), bitmap.palette.last()));
            }
        }
    }
}

/// Sends `packet` to the stream's decoder, receiving frames while the decoder is full.
fn feed(stream: &mut Stream, packet: &Packet, frames: &mut Frames) {
    while stream.frames < MAX_FRAMES {
        let sent = match &mut stream.decoder {
            Decoder::Video(decoder) => decoder.send_packet(packet),
            Decoder::Audio(decoder) => decoder.send_packet(packet),
        };
        let received = drain(stream, frames);
        if !matches!(sent, Ok(SendOutcome::Full)) || received == 0 {
            return;
        }
    }
}

/// Receives frames until the decoder needs input, ends, fails or has given [`MAX_FRAMES`]; reads every frame's
/// pictures or samples. Returns the frames received.
fn drain(stream: &mut Stream, frames: &mut Frames) -> usize {
    let mut received = 0;
    while stream.frames < MAX_FRAMES {
        let outcome = match &mut stream.decoder {
            Decoder::Video(decoder) => decoder.receive_frame(&mut frames.video),
            Decoder::Audio(decoder) => decoder.receive_frame(&mut frames.audio),
        };
        if !matches!(outcome, Ok(ReceiveOutcome::Frame)) {
            break;
        }
        match stream.decoder {
            Decoder::Video(_) => read_picture(&frames.video),
            Decoder::Audio(_) => read_samples(&frames.audio, &mut frames.samples),
        }
        stream.frames += 1;
        received += 1;
    }
    received
}

/// Reads every field and plane of a picture, touching each plane's first and last byte.
fn read_picture(frame: &VideoFrame) {
    std::hint::black_box((frame.width(), frame.height(), frame.pts(), frame.duration()));
    std::hint::black_box((frame.is_keyframe(), frame.pixel_format(), frame.colour()));
    for index in 0..4 {
        if let Some(plane) = frame.plane(index) {
            std::hint::black_box((plane.data.first(), plane.data.last(), plane.stride));
        }
    }
}

/// Reads every field and plane of an audio frame and converts its samples to interleaved floats.
fn read_samples(frame: &AudioFrame, samples: &mut [f32]) {
    std::hint::black_box((
        frame.sample_format(),
        frame.sample_rate(),
        frame.sample_count(),
    ));
    std::hint::black_box(frame.pts());
    for index in 0..frame.channel_count() {
        std::hint::black_box(frame.channel_position(index));
        if let Some(plane) = frame.plane(index) {
            std::hint::black_box((plane.first(), plane.last()));
        }
    }
    std::hint::black_box(frame.copy_to_f32_interleaved(samples));
}
