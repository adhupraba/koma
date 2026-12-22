//! What a demuxer reports about a file: its duration, chapters and streams.

use koma_core::{ChannelPosition, ColourDescription, MediaTime, PixelFormat, TimeBase};

/// A fraction with a positive numerator and denominator, such as a frame rate or a sample aspect ratio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rational {
    /// The numerator, greater than zero.
    pub num: u32,
    /// The denominator, greater than zero.
    pub den: u32,
}

/// What a file says about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaInfo {
    /// The container's start time, when it has one.
    pub start_time: Option<MediaTime>,
    /// The container's duration, when it is known and positive.
    pub duration: Option<MediaTime>,
    /// The chapters, in file order; chapters with an unusable start are left out.
    pub chapters: Vec<ChapterInfo>,
    /// The streams; `StreamInfo::index` is the position in this list.
    pub streams: Vec<StreamInfo>,
}

/// One chapter.
#[derive(Debug, Clone, PartialEq)]
pub struct ChapterInfo {
    /// Where the chapter starts.
    pub start: MediaTime,
    /// The chapter's title, cut at 1 KiB; `None` when absent or empty.
    pub title: Option<String>,
}

/// One stream of the file.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamInfo {
    /// The stream's index in the file.
    pub index: usize,
    /// The kind of stream, with the details of video and audio.
    pub kind: StreamKind,
    /// FFmpeg's name of the codec.
    pub codec: String,
    /// The unit of the stream's timestamps; `None` when the file gives an unusable one.
    pub time_base: Option<TimeBase>,
    /// The stream's first timestamp, when known.
    pub start_time: Option<MediaTime>,
    /// The stream's duration, when known and positive.
    pub duration: Option<MediaTime>,
    /// The language tag, cut at 32 bytes; `None` when absent or empty.
    pub language: Option<String>,
    /// The title, cut at 1 KiB; `None` when absent or empty.
    pub title: Option<String>,
    /// The stream's flags.
    pub disposition: Disposition,
}

/// The kind of a stream.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum StreamKind {
    /// A video stream.
    Video(VideoInfo),
    /// An audio stream.
    Audio(AudioInfo),
    /// A subtitle stream.
    Subtitle,
    /// A file attached to the container, such as a font ([`Demuxer::attachments`](crate::Demuxer::attachments)).
    Attachment,
    /// Data or anything FFmpeg cannot name.
    Other,
}

/// A file attached to the container, such as a font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment<'a> {
    /// The file name the container gives, cut at 1 KiB; empty when it gives none.
    pub name: String,
    /// The MIME type the container gives, cut at 1 KiB; empty when it gives none.
    pub mime: String,
    /// The file's bytes, borrowed from the demuxer.
    pub data: &'a [u8],
}

/// A stream's flags (`AV_DISPOSITION_*`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per FFmpeg disposition bit; a bit set type would add nothing"
)]
pub struct Disposition {
    /// The stream to play when the viewer chooses nothing.
    pub default: bool,
    /// Subtitles meant to be shown always (for foreign speech).
    pub forced: bool,
    /// Made for viewers who are hard of hearing.
    pub hearing_impaired: bool,
    /// Made for viewers who are blind or have low vision.
    pub visual_impaired: bool,
    /// Cover art stored as a video stream; not a video track.
    pub attached_pic: bool,
}

/// What a video stream reports.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    /// The coded width in pixels, when positive.
    pub width: Option<u32>,
    /// The coded height in pixels, when positive.
    pub height: Option<u32>,
    /// The shape of one pixel, when the file gives one.
    pub sample_aspect_ratio: Option<Rational>,
    /// The average frame rate, when the file gives one.
    pub frame_rate: Option<Rational>,
    /// Koma's name of the pixel format.
    pub pixel_format: PixelFormat,
    /// FFmpeg's `AVPixelFormat` value, as reported.
    pub raw_pixel_format: i32,
    /// The colour codes.
    pub colour: ColourDescription,
}

/// What an audio stream reports.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
    /// The sample rate in hertz, when positive.
    pub sample_rate: Option<u32>,
    /// The number of channels the file declares; 0 when it gives none. `channel_positions` keeps at most 64 entries
    /// (`MAX_CHANNELS`), so it can be shorter than this count.
    pub channel_count: usize,
    /// The position of each channel (at most 64).
    pub channel_positions: Vec<ChannelPosition>,
}
