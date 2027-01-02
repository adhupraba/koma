//! Describes a decoded [`VideoFrame`] as a [`SourceFrame`] or [`GpuFrame`], and a [`SubtitleCanvas`] as a
//! [`SubtitleImage`], for [`koma_render`], and tells when a picture drawn now is on the screen.

use std::time::{Duration, Instant};

use koma_ffmpeg::VideoFrame;
use koma_render::SubtitleImage;
use koma_render::frame::{GpuFrame, Plane, SourceFrame};
use koma_render::layout::Rect;
use koma_subs::SubtitleCanvas;

/// The refresh rate taken for a monitor that does not tell its own, in millihertz.
const DEFAULT_REFRESH_MHZ: u32 = 60_000;

/// When a picture that is drawn at `now` is expected on the screen: one refresh period of the monitor later, and of
/// 60 Hz when `refresh_millihertz` is `None` or zero. It is the moment to ask [`crate::Player::frame_at`] for.
#[must_use]
pub fn display_time(now: Instant, refresh_millihertz: Option<u32>) -> Instant {
    let millihertz = refresh_millihertz
        .filter(|&rate| rate > 0)
        .unwrap_or(DEFAULT_REFRESH_MHZ);
    now + Duration::from_nanos(1_000_000_000_000 / u64::from(millihertz))
}

/// Borrows `frame`'s zero-copy hardware surface and colour/HDR metadata as a [`GpuFrame`], or returns
/// `None` when `frame` is a software picture or empty.
#[must_use]
pub fn gpu_frame(frame: &VideoFrame, sample_aspect: (u32, u32)) -> Option<GpuFrame<'_>> {
    GpuFrame::from_surface(
        frame.hw_surface(),
        sample_aspect,
        frame.colour(),
        frame.hdr(),
    )
}

/// Borrows `frame`'s planes, colour description and HDR metadata as a [`SourceFrame`].
///
/// Any plane that `frame` does not hold becomes an empty slice with stride 0, so [`SourceFrame::check`] reports it.
#[must_use]
pub fn source_frame(frame: &VideoFrame, sample_aspect: (u32, u32)) -> SourceFrame<'_> {
    let planes = std::array::from_fn(|index| match frame.plane(index) {
        Some(plane) => Plane {
            data: plane.data,
            stride: plane.stride,
        },
        None => Plane {
            data: &[],
            stride: 0,
        },
    });
    SourceFrame {
        format: frame.pixel_format(),
        width: frame.width(),
        height: frame.height(),
        planes,
        sample_aspect,
        colour: frame.colour(),
        hdr: frame.hdr(),
    }
}

/// Borrows `canvas`'s pixels as a [`SubtitleImage`], with its dirty box as the content, so that
/// [`koma_render::Renderer::set_subtitles`] can upload it without copying.
#[must_use]
pub fn subtitle_image(canvas: &SubtitleCanvas) -> SubtitleImage<'_> {
    SubtitleImage {
        pixels: canvas.pixels(),
        width: canvas.width(),
        height: canvas.height(),
        content: canvas.dirty().map(|area| Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: area.height,
        }),
    }
}

#[cfg(test)]
mod tests {
    use koma_core::{
        ColourMatrix, ColourPrimaries, ColourTransfer, ContentLight, HdrMetadata, PixelFormat,
        hw::{CropRect, SemiPlanarFormat},
    };
    use koma_ffmpeg::{Packet, ReceiveOutcome, StreamKind, VideoDecoder, VideoFrame};
    use koma_render::frame::RenderError;
    use koma_subs::bitmap::BitmapImage;

    use super::*;
    use crate::test_media::{H264_AAC_MP4, HDR10_META_MKV, HEVC10_FEATURES_MKV, demuxer};

    fn first_video_frame(clip: &[u8]) -> (VideoFrame, (u32, u32)) {
        let mut file = demuxer(clip);
        let videos: Vec<_> = file
            .info()
            .streams
            .iter()
            .filter_map(|s| match &s.kind {
                StreamKind::Video(video) => Some(video),
                _ => None,
            })
            .collect();
        let sar = videos[0]
            .sample_aspect_ratio
            .map_or((0, 1), |r| (r.num, r.den));
        file.set_active_streams(&[0]);
        let mut decoder = VideoDecoder::open(&file, 0, std::num::NonZeroU32::new(1)).unwrap();
        let mut packet = Packet::new().unwrap();
        let mut frame = VideoFrame::new().unwrap();
        loop {
            assert!(file.read_packet(&mut packet).unwrap());
            decoder.send_packet(&packet).unwrap();
            if decoder.receive_frame(&mut frame).unwrap() == ReceiveOutcome::Frame {
                return (frame, sar);
            }
        }
    }

    #[test]
    fn display_time_adds_one_refresh_period_or_sixty_hz_default() {
        let now = Instant::now();
        let later = |refresh| display_time(now, refresh).duration_since(now);
        assert_eq!(later(Some(165_000)), Duration::from_nanos(6_060_606));
        assert_eq!(later(None), Duration::from_nanos(16_666_666));
        assert_eq!(later(Some(0)), Duration::from_nanos(16_666_666));
    }

    #[test]
    fn describes_h264_eight_bit_frame_and_passes_check() {
        let (frame, sar) = first_video_frame(H264_AAC_MP4);
        let src = source_frame(&frame, sar);
        assert_eq!(src.format, PixelFormat::Yuv420p);
        assert_eq!((src.width, src.height), (frame.width(), frame.height()));
        assert_eq!(src.sample_aspect, sar);
        assert_eq!(src.colour, frame.colour());
        assert_eq!(src.hdr, HdrMetadata::default());
        for (i, plane) in src.planes.iter().enumerate() {
            let expected = frame.plane(i).expect("decoded plane present");
            assert_eq!(plane.data.as_ptr(), expected.data.as_ptr());
            assert_eq!(plane.data.len(), expected.data.len());
            assert_eq!(plane.stride, expected.stride);
        }
        assert_eq!(src.check(), Ok(()));
    }

    #[test]
    fn describes_hevc_ten_bit_frame_and_passes_check() {
        let (frame, sar) = first_video_frame(HEVC10_FEATURES_MKV);
        let src = source_frame(&frame, sar);
        assert_eq!(src.format, PixelFormat::Yuv420p10);
        assert_eq!((src.width, src.height), (frame.width(), frame.height()));
        assert_eq!(src.sample_aspect, sar);
        for (i, plane) in src.planes.iter().enumerate() {
            let expected = frame.plane(i).expect("decoded plane present");
            assert_eq!(plane.data.as_ptr(), expected.data.as_ptr());
            assert_eq!(plane.data.len(), expected.data.len());
            assert_eq!(plane.stride, expected.stride);
        }
        assert_eq!(src.check(), Ok(()));
    }

    #[test]
    fn describes_hdr10_metadata_and_colour_and_passes_check() {
        let (frame, sar) = first_video_frame(HDR10_META_MKV);
        let src = source_frame(&frame, sar);
        assert_eq!(src.format, PixelFormat::Yuv420p10);
        assert_eq!((src.width, src.height), (320, 240));
        assert_eq!(src.sample_aspect, sar);
        assert_eq!(src.colour.matrix, ColourMatrix::Bt2020Ncl);
        assert_eq!(src.colour.primaries, ColourPrimaries::Bt2020);
        assert_eq!(src.colour.transfer, ColourTransfer::Pq);
        assert_eq!(
            src.hdr.content_light,
            Some(ContentLight {
                max_cll: 1000,
                max_fall: 400,
            })
        );
        let mastering = src.hdr.mastering.expect("hdr10 mastering metadata present");
        assert!((mastering.max_nits - 1000.0).abs() < 1e-3);
        assert_eq!(src.check(), Ok(()));
    }

    #[test]
    fn empty_frame_maps_missing_planes_to_empty_slices() {
        koma_ffmpeg::init().unwrap();
        let empty = VideoFrame::new().unwrap();
        let src = source_frame(&empty, (16, 15));
        assert_eq!(src.format, PixelFormat::Other);
        assert_eq!((src.width, src.height), (0, 0));
        assert_eq!(src.sample_aspect, (16, 15));
        for plane in src.planes {
            assert!(plane.data.is_empty());
            assert_eq!(plane.stride, 0);
        }
        assert_eq!(src.check(), Err(RenderError::UnsupportedFormat));
    }

    #[test]
    fn a_canvas_is_lent_as_a_subtitle_image() {
        let mut canvas = SubtitleCanvas::new(6, 4).unwrap();
        let image = subtitle_image(&canvas);
        assert_eq!((image.width, image.height), (6, 4));
        assert_eq!(image.pixels.len(), 96);
        assert_eq!(image.content, None);

        let opaque = BitmapImage::from_indexed(3, 2, 2, 1, 2, &[0, 0], &[u32::MAX]).unwrap();
        let video = koma_subs::Rect {
            x: 0,
            y: 0,
            width: 6,
            height: 4,
        };
        canvas.compose_bitmaps(&[opaque], (6, 4), video);
        let image = subtitle_image(&canvas);
        assert_eq!(
            image.content,
            Some(Rect {
                x: 3,
                y: 2,
                width: 2,
                height: 1,
            })
        );
        assert!(std::ptr::eq(image.pixels, canvas.pixels()));
    }

    #[test]
    fn gpu_frame_returns_none_for_software_and_empty_frames() {
        let (frame, sar) = first_video_frame(H264_AAC_MP4);
        assert!(gpu_frame(&frame, sar).is_none());

        let empty = VideoFrame::new().unwrap();
        assert!(gpu_frame(&empty, (1, 1)).is_none());
    }

    #[test]
    fn gpu_frame_borrows_a_hardware_surface_and_the_frame_metadata() {
        let (mut frame, sar) = first_video_frame(HDR10_META_MKV);
        let (colour, hdr) = (frame.colour(), frame.hdr());
        frame.set_fake_hw_surface();

        let gpu = gpu_frame(&frame, sar).expect("fake hardware frame yields a GpuFrame");
        assert_eq!(gpu.sample_aspect, sar);
        assert_eq!(gpu.colour, colour);
        assert_eq!(gpu.hdr, hdr);
        assert_eq!(gpu.surface.format(), SemiPlanarFormat::Nv12);
        assert_eq!(gpu.surface.coded_size(), (16, 16));
        assert_eq!(gpu.surface.crop(), CropRect::full(16, 16));
    }
}
