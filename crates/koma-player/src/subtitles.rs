//! Subtitles: what the demux thread hands on to the thread that draws them.

mod layout;
mod queue;
mod store;
#[cfg(test)]
mod tests;
mod text;
mod worker;

use std::sync::Arc;

use koma_core::PlaybackError;
use koma_ffmpeg::{Attachment, Demuxer, Packet, SubtitleDecoder, VideoInfo};
use koma_render::colour::{self, Matrix};
use koma_subs::fonts::is_font_attachment;
use koma_subs::{VideoColour, VideoMatrix};

use crate::decode::playback_error;

pub(crate) use self::queue::{CanvasQueue, Visible};
pub(crate) use self::store::{StoredPacket, SubtitleStore};
pub(crate) use self::worker::{SubtitleCommand, SubtitleNote, SubtitleWorker};

/// The most bytes of subtitle packets kept, over all tracks of a film: 32 MiB.
pub(crate) const STORE_LIMIT: usize = 33_554_432;

/// The most bytes of font attachments copied from a file: 64 MiB.
pub(crate) const FONT_LIMIT: usize = 67_108_864;

/// What a packet counts beside [`Packet::size`], so that a file of tiny packets is bounded too.
pub(crate) const OVERHEAD: usize = 512;

/// What a subtitle packet counts against a limit.
pub(crate) fn cost(packet: &Packet) -> usize {
    packet.size().saturating_add(OVERHEAD)
}

/// How many packets the store hands out at a time, so that it is not locked for long.
pub(crate) const BATCH: usize = 64;

/// How the packets of a track of one part are turned into pictures.
pub(crate) enum SubtitleSource {
    /// `libass` takes the packets as they are, after this codec header.
    Ass(Arc<[u8]>),
    /// The decoder gives ASS lines.
    Text(Box<SubtitleDecoder>),
    /// The decoder gives bitmaps.
    Bitmap(
        #[cfg_attr(not(test), expect(dead_code, reason = "used from plan task 12"))]
        Box<SubtitleDecoder>,
    ),
    /// The decoder did not open.
    Unsupported(PlaybackError),
}

impl SubtitleSource {
    /// The source for the subtitle stream `stream` of `demuxer`.
    pub(crate) fn open(demuxer: &Demuxer, stream: usize) -> Self {
        let info = demuxer.info().streams.get(stream);
        let codec = info.map_or("", |info| info.codec.as_str());
        if matches!(codec, "ass" | "ssa") {
            return Self::Ass(demuxer.codec_private(stream).into());
        }
        let is_bitmap = matches!(
            codec,
            "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub"
        );
        match SubtitleDecoder::open(demuxer, stream) {
            Ok(decoder) if is_bitmap => Self::Bitmap(Box::new(decoder)),
            Ok(decoder) => Self::Text(Box::new(decoder)),
            Err(error) => Self::Unsupported(playback_error(error)),
        }
    }
}

/// A font that a file brings for its subtitles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Font {
    /// The file name of the attachment.
    pub(crate) name: String,
    /// The font file.
    pub(crate) data: Arc<[u8]>,
}

/// The fonts among the attachments, in order, up to the first that would take their total over `limit` bytes.
pub(crate) fn fonts<'a>(
    attachments: impl Iterator<Item = Attachment<'a>>,
    limit: usize,
) -> Vec<Font> {
    let mut total = 0_usize;
    attachments
        .filter(|attachment| is_font_attachment(&attachment.name, &attachment.mime))
        .take_while(|attachment| {
            total = total.saturating_add(attachment.data.len());
            total <= limit
        })
        .map(|attachment| Font {
            name: attachment.name,
            data: attachment.data.into(),
        })
        .collect()
}

/// What subtitles need to know about the video they are drawn over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VideoGeometry {
    /// The coded width in pixels.
    pub(crate) width: u32,
    /// The coded height in pixels.
    pub(crate) height: u32,
    /// The shape of one pixel `(num, den)`; `(0, 1)` when the stream does not say.
    pub(crate) sample_aspect: (u32, u32),
    /// The matrix and range that the picture is shown with.
    pub(crate) colour: VideoColour,
    /// Pictures a second, when the file says.
    pub(crate) frame_rate: Option<f64>,
}

impl VideoGeometry {
    /// The geometry of a video stream; `None` when it does not give its size.
    pub(crate) fn new(video: &VideoInfo, sample_aspect: (u32, u32)) -> Option<Self> {
        video.width.zip(video.height).map(|(width, height)| {
            let resolved = colour::resolve(&video.colour, video.pixel_format, width, height);
            let matrix = match resolved.matrix {
                Matrix::Bt601 => VideoMatrix::Bt601,
                Matrix::Bt709 => VideoMatrix::Bt709,
                Matrix::Bt2020 => VideoMatrix::Bt2020,
            };
            let full_range = resolved.full_range;
            Self {
                width,
                height,
                sample_aspect,
                colour: VideoColour { matrix, full_range },
                frame_rate: video
                    .frame_rate
                    .map(|rate| f64::from(rate.num) / f64::from(rate.den)),
            }
        })
    }
}
