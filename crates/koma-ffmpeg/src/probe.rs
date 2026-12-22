//! The pure mapping from plain probe data, copied out of FFmpeg, to [`MediaInfo`].

use ffmpeg_sys_next as sys;
use koma_core::TimeBase;

use crate::error::FfmpegError;
use crate::formats::{RawColour, channel_positions, colour, has_flag, pixel_format};
use crate::info::{
    AudioInfo, ChapterInfo, Disposition, MediaInfo, Rational, StreamInfo, StreamKind, VideoInfo,
};
use crate::text::{LANGUAGE_MAX, TITLE_MAX, bounded_text};
use crate::time::{MICROSECONDS, media_duration, media_time};

/// The most chapters a file may have (ADR-0026).
pub(crate) const MAX_CHAPTERS: usize = 1000;

/// How many of a file's `count` chapters the FFI layer copies: at most one past [`MAX_CHAPTERS`], enough for
/// [`map_probe`] to see that there are too many without copying every chapter of a huge list.
pub(crate) fn chapters_to_copy(count: usize) -> usize {
    count.min(MAX_CHAPTERS + 1)
}

const VIDEO: i32 = sys::AVMediaType::AVMEDIA_TYPE_VIDEO as i32;
const AUDIO: i32 = sys::AVMediaType::AVMEDIA_TYPE_AUDIO as i32;
const SUBTITLE: i32 = sys::AVMediaType::AVMEDIA_TYPE_SUBTITLE as i32;
const ATTACHMENT: i32 = sys::AVMediaType::AVMEDIA_TYPE_ATTACHMENT as i32;

/// What the demuxer read about the container, as plain numbers.
#[derive(Debug, Clone)]
pub struct ProbeData {
    /// `AVFormatContext::start_time`, in microseconds.
    pub start_time: i64,
    /// `AVFormatContext::duration`, in microseconds.
    pub duration: i64,
    /// `AVFormatContext::nb_chapters`.
    pub chapter_count: usize,
    /// The chapters read.
    pub chapters: Vec<ChapterData>,
    /// The streams read.
    pub streams: Vec<StreamData>,
}

/// One chapter as FFmpeg stores it.
#[derive(Debug, Clone)]
pub struct ChapterData {
    /// The chapter's time base as (numerator, denominator).
    pub time_base: (i32, i32),
    /// The start in `time_base` ticks.
    pub start: i64,
    /// The raw bytes of the `title` tag.
    pub title: Option<Vec<u8>>,
}

/// One stream as FFmpeg stores it.
#[derive(Debug, Clone)]
pub struct StreamData {
    /// `AVMediaType`.
    pub media_type: i32,
    /// The codec's name.
    pub codec: String,
    /// The stream's time base as (numerator, denominator).
    pub time_base: (i32, i32),
    /// The first timestamp in `time_base` ticks.
    pub start_time: i64,
    /// The duration in `time_base` ticks.
    pub duration: i64,
    /// The `AV_DISPOSITION_*` bits.
    pub disposition: i32,
    /// The raw bytes of the `language` tag.
    pub language: Option<Vec<u8>>,
    /// The raw bytes of the `title` tag.
    pub title: Option<Vec<u8>>,
    /// Coded width.
    pub width: i32,
    /// Coded height.
    pub height: i32,
    /// The sample aspect ratio as (numerator, denominator).
    pub sample_aspect_ratio: (i32, i32),
    /// The average frame rate as (numerator, denominator).
    pub frame_rate: (i32, i32),
    /// The codec parameters' `format`: an `AVPixelFormat` for video.
    pub format: i32,
    /// The colour codes.
    pub colour: RawColour,
    /// Audio sample rate.
    pub sample_rate: i32,
    /// `AVChannelOrder` of the layout.
    pub channel_order: u32,
    /// The layout's channel count.
    pub channel_count: i32,
    /// The layout's native channel mask.
    pub channel_mask: u64,
    /// The raw `id` of each custom channel, at most 64.
    pub channel_ids: Vec<i32>,
}

/// A positive number, or `None`.
fn positive(value: i32) -> Option<u32> {
    u32::try_from(value).ok().filter(|v| *v > 0)
}

/// A positive fraction, or `None`.
fn rational((num, den): (i32, i32)) -> Option<Rational> {
    Some(Rational {
        num: positive(num)?,
        den: positive(den)?,
    })
}

/// Bounded text, `None` when absent or empty.
fn tag(bytes: Option<&[u8]>, max: usize) -> Option<String> {
    bytes
        .map(|bytes| bounded_text(bytes, max))
        .filter(|text| !text.is_empty())
}

fn map_chapter(data: &ChapterData) -> Option<ChapterInfo> {
    let base = TimeBase::new(data.time_base.0, data.time_base.1);
    Some(ChapterInfo {
        start: media_time(data.start, base)?,
        title: tag(data.title.as_deref(), TITLE_MAX),
    })
}

fn map_kind(data: &StreamData) -> StreamKind {
    match data.media_type {
        VIDEO => StreamKind::Video(VideoInfo {
            width: positive(data.width),
            height: positive(data.height),
            sample_aspect_ratio: rational(data.sample_aspect_ratio),
            frame_rate: rational(data.frame_rate),
            pixel_format: pixel_format(data.format),
            raw_pixel_format: data.format,
            colour: colour(data.colour),
        }),
        AUDIO => {
            let count = usize::try_from(data.channel_count).unwrap_or(0);
            StreamKind::Audio(AudioInfo {
                sample_rate: positive(data.sample_rate),
                channel_count: count,
                channel_positions: channel_positions(
                    data.channel_order,
                    count,
                    data.channel_mask,
                    &data.channel_ids,
                ),
            })
        }
        SUBTITLE => StreamKind::Subtitle,
        ATTACHMENT => StreamKind::Attachment,
        _ => StreamKind::Other,
    }
}

fn map_stream(index: usize, data: &StreamData) -> StreamInfo {
    let base = TimeBase::new(data.time_base.0, data.time_base.1);
    let flag = |flag| has_flag(data.disposition, flag);
    StreamInfo {
        index,
        kind: map_kind(data),
        codec: data.codec.clone(),
        time_base: base,
        start_time: media_time(data.start_time, base),
        duration: media_duration(data.duration, base),
        language: tag(data.language.as_deref(), LANGUAGE_MAX),
        title: tag(data.title.as_deref(), TITLE_MAX),
        disposition: Disposition {
            default: flag(sys::AV_DISPOSITION_DEFAULT),
            forced: flag(sys::AV_DISPOSITION_FORCED),
            hearing_impaired: flag(sys::AV_DISPOSITION_HEARING_IMPAIRED),
            visual_impaired: flag(sys::AV_DISPOSITION_VISUAL_IMPAIRED),
            attached_pic: flag(sys::AV_DISPOSITION_ATTACHED_PIC),
        },
    }
}

/// Maps probe data to [`MediaInfo`]. Invalid numbers become `None`; a stream's index is its position.
///
/// # Errors
/// [`FfmpegError::TooManyChapters`] when the file has more than `MAX_CHAPTERS` (1,000) chapters.
pub fn map_probe(data: &ProbeData) -> Result<MediaInfo, FfmpegError> {
    if data.chapter_count.max(data.chapters.len()) > MAX_CHAPTERS {
        return Err(FfmpegError::TooManyChapters);
    }
    Ok(MediaInfo {
        start_time: media_time(data.start_time, MICROSECONDS),
        duration: media_duration(data.duration, MICROSECONDS),
        chapters: data.chapters.iter().filter_map(map_chapter).collect(),
        streams: data
            .streams
            .iter()
            .enumerate()
            .map(|(index, stream)| map_stream(index, stream))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_core::{
        ChannelPosition as P, ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries,
        ColourRange, ColourTransfer, MediaTime, PixelFormat,
    };

    const NOPTS: i64 = sys::AV_NOPTS_VALUE;

    fn colour_codes() -> RawColour {
        RawColour {
            matrix: sys::AVColorSpace::AVCOL_SPC_BT2020_NCL as u32,
            range: sys::AVColorRange::AVCOL_RANGE_MPEG as u32,
            primaries: sys::AVColorPrimaries::AVCOL_PRI_BT2020 as u32,
            transfer: sys::AVColorTransferCharacteristic::AVCOL_TRC_SMPTE2084 as u32,
            chroma: sys::AVChromaLocation::AVCHROMA_LOC_TOPLEFT as u32,
        }
    }

    fn stream(media_type: sys::AVMediaType) -> StreamData {
        StreamData {
            media_type: media_type as i32,
            codec: "x".into(),
            time_base: (1, 1000),
            start_time: 0,
            duration: 2000,
            disposition: 0,
            language: None,
            title: None,
            width: 0,
            height: 0,
            sample_aspect_ratio: (0, 1),
            frame_rate: (0, 1),
            format: -1,
            colour: colour_codes(),
            sample_rate: 0,
            channel_order: 0,
            channel_count: 0,
            channel_mask: 0,
            channel_ids: Vec::new(),
        }
    }

    fn video() -> StreamData {
        StreamData {
            codec: "hevc".into(),
            disposition: sys::AV_DISPOSITION_DEFAULT,
            width: 320,
            height: 240,
            sample_aspect_ratio: (1, 1),
            frame_rate: (25, 1),
            format: sys::AVPixelFormat::AV_PIX_FMT_YUV420P10LE as i32,
            ..stream(sys::AVMediaType::AVMEDIA_TYPE_VIDEO)
        }
    }

    fn audio() -> StreamData {
        let native = sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE as u32;
        StreamData {
            codec: "aac".into(),
            language: Some(b"eng".to_vec()),
            title: Some(b"Main".to_vec()),
            sample_rate: 48_000,
            channel_order: native,
            channel_count: 6,
            channel_mask: 0b110_0000_1111,
            ..stream(sys::AVMediaType::AVMEDIA_TYPE_AUDIO)
        }
    }

    fn chapter(start: i64, title: &str) -> ChapterData {
        ChapterData {
            time_base: (1, 1000),
            start,
            title: Some(title.as_bytes().to_vec()),
        }
    }

    fn sample() -> ProbeData {
        ProbeData {
            start_time: -21_000,
            duration: 2_021_000,
            chapter_count: 2,
            chapters: vec![chapter(0, "Opening"), chapter(1000, "Ending")],
            streams: vec![video(), audio()],
        }
    }

    fn only_stream(data: StreamData) -> StreamInfo {
        let mut probe = sample();
        probe.streams = vec![data];
        map_probe(&probe).unwrap().streams.remove(0)
    }

    fn video_of(info: StreamInfo) -> Option<VideoInfo> {
        match info.kind {
            StreamKind::Video(video) => Some(video),
            _ => None,
        }
    }

    fn audio_of(info: StreamInfo) -> Option<AudioInfo> {
        match info.kind {
            StreamKind::Audio(audio) => Some(audio),
            _ => None,
        }
    }

    #[test]
    fn a_full_probe_maps_every_field() {
        let info = map_probe(&sample()).unwrap();
        assert_eq!(info.start_time, MediaTime::from_millis(-21));
        assert_eq!(info.duration, MediaTime::from_millis(2021));
        assert_eq!(
            info.chapters,
            vec![
                ChapterInfo {
                    start: MediaTime::ZERO,
                    title: Some("Opening".into())
                },
                ChapterInfo {
                    start: MediaTime::from_millis(1000).unwrap(),
                    title: Some("Ending".into())
                },
            ]
        );
        assert_eq!(info.streams.len(), 2);
        let first = &info.streams[0];
        assert_eq!(first.index, 0);
        assert_eq!(first.codec, "hevc");
        assert_eq!(first.time_base, TimeBase::new(1, 1000));
        assert_eq!(first.start_time, Some(MediaTime::ZERO));
        assert_eq!(first.duration, MediaTime::from_millis(2000));
        assert_eq!((first.language.clone(), first.title.clone()), (None, None));
        assert_eq!(
            first.disposition,
            Disposition {
                default: true,
                ..Disposition::default()
            }
        );
        assert_eq!(
            first.kind,
            StreamKind::Video(VideoInfo {
                width: Some(320),
                height: Some(240),
                sample_aspect_ratio: Some(Rational { num: 1, den: 1 }),
                frame_rate: Some(Rational { num: 25, den: 1 }),
                pixel_format: PixelFormat::Yuv420p10,
                raw_pixel_format: 62,
                colour: ColourDescription {
                    matrix: ColourMatrix::Bt2020Ncl,
                    range: ColourRange::Limited,
                    primaries: ColourPrimaries::Bt2020,
                    transfer: ColourTransfer::Pq,
                    chroma: ChromaLocation::TopLeft,
                },
            })
        );
        assert_eq!(
            info.streams[1],
            StreamInfo {
                index: 1,
                kind: StreamKind::Audio(AudioInfo {
                    sample_rate: Some(48_000),
                    channel_count: 6,
                    channel_positions: vec![
                        P::FrontLeft,
                        P::FrontRight,
                        P::FrontCentre,
                        P::LowFrequency,
                        P::SideLeft,
                        P::SideRight,
                    ],
                }),
                codec: "aac".into(),
                time_base: TimeBase::new(1, 1000),
                start_time: Some(MediaTime::ZERO),
                duration: MediaTime::from_millis(2000),
                language: Some("eng".into()),
                title: Some("Main".into()),
                disposition: Disposition::default(),
            }
        );
    }

    #[test]
    fn missing_timestamps_become_none() {
        let mut probe = sample();
        probe.start_time = NOPTS;
        probe.duration = NOPTS;
        probe.chapters.clear();
        probe.chapter_count = 0;
        for stream in &mut probe.streams {
            stream.start_time = NOPTS;
            stream.duration = NOPTS;
            stream.time_base = (0, 0);
        }
        let info = map_probe(&probe).unwrap();
        assert_eq!((info.start_time, info.duration), (None, None));
        for stream in &info.streams {
            assert_eq!(
                (stream.time_base, stream.start_time, stream.duration),
                (None, None, None)
            );
        }
        probe.duration = 0;
        assert_eq!(map_probe(&probe).unwrap().duration, None);
    }

    #[test]
    fn bad_numbers_become_none() {
        let bad = StreamData {
            width: -5,
            height: 0,
            sample_aspect_ratio: (0, 1),
            frame_rate: (25, 0),
            ..video()
        };
        let info = video_of(only_stream(bad)).unwrap();
        assert_eq!(
            (
                info.width,
                info.height,
                info.sample_aspect_ratio,
                info.frame_rate
            ),
            (None, None, None, None)
        );
        let negative = StreamData {
            sample_aspect_ratio: (-1, 1),
            frame_rate: (-25, 1),
            ..video()
        };
        let info = video_of(only_stream(negative)).unwrap();
        assert_eq!((info.sample_aspect_ratio, info.frame_rate), (None, None));
        let bad = StreamData {
            sample_rate: -1,
            channel_count: -2,
            ..audio()
        };
        let info = audio_of(only_stream(bad)).unwrap();
        assert_eq!(info.sample_rate, None);
        assert_eq!(info.channel_count, 0);
        assert_eq!(info.channel_positions, Vec::new());
    }

    #[test]
    fn dispositions_are_read_bit_by_bit() {
        let with = |bits: i32| {
            only_stream(StreamData {
                disposition: bits,
                ..video()
            })
            .disposition
        };
        assert_eq!(
            with(sys::AV_DISPOSITION_FORCED | sys::AV_DISPOSITION_ATTACHED_PIC),
            Disposition {
                forced: true,
                attached_pic: true,
                ..Disposition::default()
            }
        );
        assert_eq!(
            with(sys::AV_DISPOSITION_HEARING_IMPAIRED | sys::AV_DISPOSITION_VISUAL_IMPAIRED),
            Disposition {
                hearing_impaired: true,
                visual_impaired: true,
                ..Disposition::default()
            }
        );
        assert_eq!(
            with(sys::AV_DISPOSITION_DEFAULT),
            Disposition {
                default: true,
                ..Disposition::default()
            }
        );
        assert_eq!(with(0), Disposition::default());
    }

    #[test]
    fn media_types_map_to_kinds() {
        use sys::AVMediaType as M;
        assert!(video_of(only_stream(audio())).is_none());
        assert!(audio_of(only_stream(video())).is_none());
        assert_eq!(
            only_stream(stream(M::AVMEDIA_TYPE_SUBTITLE)).kind,
            StreamKind::Subtitle
        );
        for other in [M::AVMEDIA_TYPE_DATA, M::AVMEDIA_TYPE_UNKNOWN] {
            assert_eq!(only_stream(stream(other)).kind, StreamKind::Other);
        }
    }

    #[test]
    fn attachment_streams_are_mapped() {
        let attachment = stream(sys::AVMediaType::AVMEDIA_TYPE_ATTACHMENT);
        assert_eq!(only_stream(attachment).kind, StreamKind::Attachment);
    }

    #[test]
    fn long_titles_and_tags_are_cut() {
        let long = StreamData {
            title: Some(vec![b'x'; 2000]),
            language: Some("ä".repeat(20).into_bytes()),
            ..audio()
        };
        let info = only_stream(long);
        assert_eq!(info.title, Some("x".repeat(1024)));
        assert_eq!(info.language, Some("ä".repeat(16)));
        let empty = StreamData {
            title: Some(Vec::new()),
            language: Some(Vec::new()),
            ..audio()
        };
        let info = only_stream(empty);
        assert_eq!((info.title, info.language), (None, None));
        let mut probe = sample();
        probe.chapters = vec![chapter(0, ""), chapter(0, &"y".repeat(2000))];
        let chapters = map_probe(&probe).unwrap().chapters;
        assert_eq!(chapters[0].title, None);
        assert_eq!(chapters[1].title, Some("y".repeat(1024)));
    }

    #[test]
    fn more_than_1000_chapters_is_an_error() {
        let mut probe = sample();
        probe.chapter_count = 1001;
        assert_eq!(map_probe(&probe), Err(FfmpegError::TooManyChapters));
        probe.chapter_count = 1000;
        assert!(map_probe(&probe).is_ok());
        probe.chapter_count = 0;
        probe.chapters = vec![chapter(0, "c"); 1001];
        assert_eq!(map_probe(&probe), Err(FfmpegError::TooManyChapters));
    }

    #[test]
    fn one_chapter_past_the_limit_is_copied() {
        assert_eq!(chapters_to_copy(0), 0);
        assert_eq!(chapters_to_copy(2), 2);
        assert_eq!(chapters_to_copy(1001), 1001);
        assert_eq!(chapters_to_copy(usize::MAX), 1001);
    }

    #[test]
    fn a_chapter_with_a_bad_time_base_is_dropped() {
        let mut probe = sample();
        probe.chapters[0].time_base = (0, 0);
        probe.chapters.push(chapter(NOPTS, "No start"));
        let chapters = map_probe(&probe).unwrap().chapters;
        assert_eq!(chapters.len(), 1);
        assert_eq!(chapters[0].title.as_deref(), Some("Ending"));
    }

    #[test]
    fn custom_layouts_use_their_ids() {
        let custom = StreamData {
            channel_order: sys::AVChannelOrder::AV_CHANNEL_ORDER_CUSTOM as u32,
            channel_count: 2,
            channel_mask: 0,
            channel_ids: vec![1, 0],
            ..audio()
        };
        assert_eq!(
            audio_of(only_stream(custom)).unwrap().channel_positions,
            vec![P::FrontRight, P::FrontLeft]
        );
    }
}
