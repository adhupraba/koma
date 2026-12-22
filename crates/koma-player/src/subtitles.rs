//! Subtitles: what the demux thread hands on to the thread that draws them.

mod layout;
mod queue;
mod store;

use std::sync::Arc;

use koma_core::PlaybackError;
use koma_ffmpeg::{Attachment, Demuxer, Packet, SubtitleDecoder, VideoInfo};
use koma_render::colour::{self, Matrix};
use koma_subs::fonts::is_font_attachment;
use koma_subs::{VideoColour, VideoMatrix};

use crate::decode::playback_error;

pub(crate) use self::store::{StoredPacket, SubtitleStore};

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
#[cfg_attr(not(test), expect(dead_code, reason = "used from plan task 8"))]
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

#[cfg(test)]
mod tests {
    use koma_core::{ColourDescription, ColourMatrix, ColourRange, PixelFormat};
    use koma_ffmpeg::Rational;

    use super::*;
    use crate::test_media::{
        HEVC10_FEATURES_MKV, SUBS_ASS_FONT_MKV, SUBS_BITMAP_MKV, SUBS_MOVTEXT_MP4, demuxer,
    };

    /// The kind of the source for a stream, and the header or error it has.
    fn source(clip: &[u8], stream: usize) -> (&'static str, Vec<u8>) {
        match SubtitleSource::open(&demuxer(clip), stream) {
            SubtitleSource::Ass(header) => ("ass", header.to_vec()),
            SubtitleSource::Text(decoder) => ("text", decoder.subtitle_header().to_vec()),
            SubtitleSource::Bitmap(decoder) => ("bitmap", decoder.subtitle_header().to_vec()),
            SubtitleSource::Unsupported(error) => ("unsupported", error.to_string().into_bytes()),
        }
    }

    #[test]
    fn each_codec_gets_its_kind_of_source() {
        let header = demuxer(SUBS_ASS_FONT_MKV).codec_private(1).to_vec();
        assert!(header.starts_with(b"[Script Info]"));
        assert_eq!(source(SUBS_ASS_FONT_MKV, 1), ("ass", header));
        for (clip, stream) in [(HEVC10_FEATURES_MKV, 3), (SUBS_MOVTEXT_MP4, 1)] {
            let (kind, header) = source(clip, stream);
            assert_eq!((kind, header.is_empty()), ("text", false));
        }
        for stream in 1..4 {
            assert_eq!(source(SUBS_BITMAP_MKV, stream), ("bitmap", Vec::new()));
        }
        // Not a subtitle stream, and no stream at all.
        for stream in [0, 99] {
            let failed = PlaybackError::Failed.to_string().into_bytes();
            assert_eq!(source(SUBS_BITMAP_MKV, stream), ("unsupported", failed));
        }
    }

    fn attachment<'a>(name: &str, mime: &str, data: &'a [u8]) -> Attachment<'a> {
        Attachment {
            name: name.to_owned(),
            mime: mime.to_owned(),
            data,
        }
    }

    #[test]
    fn fonts_are_copied_in_order_within_the_limit() {
        let files = [
            attachment("a.ttf", "font/ttf", b"1234"),
            attachment("cover.png", "image/png", b"123456789"),
            attachment("b.otf", "", b"123"),
            attachment("c.ttf", "", b"12"),
            attachment("d.ttf", "", b""),
        ];
        let names = |limit| {
            let fonts = fonts(files.iter().cloned(), limit);
            fonts.into_iter().map(|font| font.name).collect::<Vec<_>>()
        };
        assert_eq!(names(9), ["a.ttf", "b.otf", "c.ttf", "d.ttf"]);
        // Nothing follows the first that does not fit.
        assert_eq!(names(8), ["a.ttf", "b.otf"]);
        assert_eq!(names(4), ["a.ttf"]);
        assert!(names(3).is_empty());
        let font = fonts(files.iter().cloned(), 4).remove(0);
        assert_eq!(&*font.data, b"1234");
    }

    fn video(width: Option<u32>, height: Option<u32>) -> VideoInfo {
        VideoInfo {
            width,
            height,
            sample_aspect_ratio: None,
            frame_rate: None,
            pixel_format: PixelFormat::Yuv420p,
            raw_pixel_format: 0,
            colour: ColourDescription::default(),
        }
    }

    #[test]
    fn the_geometry_has_the_colour_the_picture_is_shown_with() {
        let mut info = video(Some(320), Some(240));
        let plain = VideoGeometry {
            width: 320,
            height: 240,
            sample_aspect: (4, 3),
            colour: VideoColour {
                matrix: VideoMatrix::Bt601,
                full_range: false,
            },
            frame_rate: None,
        };
        assert_eq!(VideoGeometry::new(&info, (4, 3)), Some(plain));
        info.colour.matrix = ColourMatrix::Bt709;
        info.colour.range = ColourRange::Full;
        info.frame_rate = Some(Rational {
            num: 30_000,
            den: 1_001,
        });
        let geometry = VideoGeometry::new(&info, (0, 1)).unwrap();
        assert_eq!(geometry.colour.matrix, VideoMatrix::Bt709);
        assert!(geometry.colour.full_range);
        assert_eq!(geometry.frame_rate, Some(30_000.0 / 1_001.0));
        info.colour.matrix = ColourMatrix::Bt2020Ncl;
        let geometry = VideoGeometry::new(&info, (0, 1)).unwrap();
        assert_eq!(geometry.colour.matrix, VideoMatrix::Bt2020);
        // Without a size there is none.
        for (width, height) in [(None, Some(240)), (Some(320), None)] {
            assert_eq!(VideoGeometry::new(&video(width, height), (1, 1)), None);
        }
    }
}
