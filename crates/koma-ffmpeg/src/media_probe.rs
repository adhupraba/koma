//! [`MediaProbe`] adapter backed by [`Demuxer`].

use koma_core::{
    ColourTransfer, HdrKind, Interrupt, MediaProbe, MediaSource, ProbeError, ProbeInfo,
    SourceError, VPath,
};

use crate::error::FfmpegError;
use crate::ffi::demux::Demuxer;
use crate::info::{MediaInfo, StreamKind};

/// Probes media files through [`Demuxer`] over a [`MediaSource`].
#[derive(Clone, Copy, Debug, Default)]
pub struct FfmpegProbe;

impl MediaProbe for FfmpegProbe {
    fn probe(
        &self,
        source: &dyn MediaSource,
        path: &VPath,
        interrupt: &Interrupt,
    ) -> Result<ProbeInfo, ProbeError> {
        probe_with_init(crate::init, source, path, interrupt)
    }
}

fn probe_with_init(
    init: fn() -> Result<crate::Versions, FfmpegError>,
    source: &dyn MediaSource,
    path: &VPath,
    interrupt: &Interrupt,
) -> Result<ProbeInfo, ProbeError> {
    if interrupt.is_triggered() {
        return Err(ProbeError::Source(SourceError::Interrupted));
    }
    init().map_err(map_ffmpeg_error)?;
    let stream = source.open(path, interrupt.clone())?;
    let demuxer = Demuxer::open(stream, interrupt.clone()).map_err(map_ffmpeg_error)?;
    Ok(probe_info_from_media_info(demuxer.info()))
}

fn probe_info_from_media_info(info: &MediaInfo) -> ProbeInfo {
    let primary = info.streams.iter().find_map(|stream| match &stream.kind {
        StreamKind::Video(video) if !stream.disposition.attached_pic => Some((stream, video)),
        _ => None,
    });
    let duration = info
        .duration
        .or_else(|| primary.and_then(|(stream, _)| stream.duration));
    let width = primary.and_then(|(_, video)| video.width);
    let height = primary.and_then(|(_, video)| video.height);
    let video_codec =
        primary.and_then(|(stream, _)| (!stream.codec.is_empty()).then(|| stream.codec.clone()));
    let hdr = primary.map_or(HdrKind::Sdr, |(_, video)| hdr_kind(video.colour.transfer));
    ProbeInfo {
        duration,
        width,
        height,
        video_codec,
        hdr,
        details_json: None,
    }
}

fn hdr_kind(transfer: ColourTransfer) -> HdrKind {
    match transfer {
        ColourTransfer::Pq => HdrKind::Hdr10,
        ColourTransfer::Hlg => HdrKind::Hlg,
        _ => HdrKind::Sdr,
    }
}

fn map_ffmpeg_error(error: FfmpegError) -> ProbeError {
    match error {
        FfmpegError::Source(source) => ProbeError::Source(source),
        FfmpegError::Interrupted => ProbeError::Source(SourceError::Interrupted),
        other => ProbeError::Unreadable(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use koma_core::fakes::MemorySource;
    use koma_core::{ColourDescription, MediaTime, PixelFormat, SourceId};

    use super::*;
    use crate::info::{AudioInfo, Disposition, StreamInfo, VideoInfo};
    use crate::test_media::{H264_AAC_MP4, HDR10_META_MKV, HEVC10_FEATURES_MKV, HLG_MKV, OPUS_OGG};

    fn vpath(name: &str) -> VPath {
        VPath::new(SourceId(1), name).unwrap()
    }

    fn video_stream(
        index: usize,
        codec: &str,
        width: Option<u32>,
        height: Option<u32>,
        transfer: ColourTransfer,
        attached_pic: bool,
        duration: Option<MediaTime>,
    ) -> StreamInfo {
        StreamInfo {
            index,
            kind: StreamKind::Video(VideoInfo {
                width,
                height,
                sample_aspect_ratio: None,
                frame_rate: None,
                pixel_format: PixelFormat::Yuv420p,
                raw_pixel_format: 0,
                colour: ColourDescription {
                    transfer,
                    ..ColourDescription::default()
                },
            }),
            codec: codec.to_owned(),
            time_base: None,
            start_time: None,
            duration,
            language: None,
            title: None,
            disposition: Disposition {
                attached_pic,
                ..Disposition::default()
            },
        }
    }

    #[test]
    fn maps_video_streams_skipping_cover_art_and_falling_back_duration() {
        let info = MediaInfo {
            start_time: None,
            duration: None,
            chapters: Vec::new(),
            streams: vec![
                video_stream(
                    0,
                    "png",
                    Some(100),
                    Some(100),
                    ColourTransfer::Srgb,
                    true,
                    MediaTime::from_millis(500),
                ),
                StreamInfo {
                    index: 1,
                    kind: StreamKind::Audio(AudioInfo {
                        sample_rate: Some(48_000),
                        channel_count: 2,
                        channel_positions: Vec::new(),
                    }),
                    codec: "aac".to_owned(),
                    time_base: None,
                    start_time: None,
                    duration: None,
                    language: None,
                    title: None,
                    disposition: Disposition::default(),
                },
                video_stream(
                    2,
                    "hevc",
                    Some(3840),
                    Some(2160),
                    ColourTransfer::Pq,
                    false,
                    MediaTime::from_millis(12_000),
                ),
            ],
        };
        assert_eq!(
            probe_info_from_media_info(&info),
            ProbeInfo {
                duration: MediaTime::from_millis(12_000),
                width: Some(3840),
                height: Some(2160),
                video_codec: Some("hevc".to_owned()),
                hdr: HdrKind::Hdr10,
                details_json: None,
            }
        );

        let container_wins = MediaInfo {
            duration: MediaTime::from_millis(99_000),
            ..info
        };
        assert_eq!(
            probe_info_from_media_info(&container_wins).duration,
            MediaTime::from_millis(99_000)
        );
    }

    #[test]
    fn maps_audio_only_empty_codec_and_all_hdr_transfers() {
        let audio_only = MediaInfo {
            start_time: None,
            duration: MediaTime::from_millis(3_000),
            chapters: Vec::new(),
            streams: Vec::new(),
        };
        assert_eq!(
            probe_info_from_media_info(&audio_only),
            ProbeInfo {
                duration: MediaTime::from_millis(3_000),
                width: None,
                height: None,
                video_codec: None,
                hdr: HdrKind::Sdr,
                details_json: None,
            }
        );

        let empty_codec = MediaInfo {
            start_time: None,
            duration: None,
            chapters: Vec::new(),
            streams: vec![video_stream(
                0,
                "",
                Some(640),
                Some(360),
                ColourTransfer::Hlg,
                false,
                None,
            )],
        };
        let mapped = probe_info_from_media_info(&empty_codec);
        assert_eq!(mapped.video_codec, None);
        assert_eq!(mapped.hdr, HdrKind::Hlg);

        assert_eq!(hdr_kind(ColourTransfer::Pq), HdrKind::Hdr10);
        assert_eq!(hdr_kind(ColourTransfer::Hlg), HdrKind::Hlg);
        assert_eq!(hdr_kind(ColourTransfer::Bt709), HdrKind::Sdr);
        assert_eq!(hdr_kind(ColourTransfer::Unspecified), HdrKind::Sdr);
    }

    #[test]
    fn maps_ffmpeg_errors_without_leaking_paths() {
        assert_eq!(
            map_ffmpeg_error(FfmpegError::Source(SourceError::TimedOut)),
            ProbeError::Source(SourceError::TimedOut)
        );
        assert_eq!(
            map_ffmpeg_error(FfmpegError::Interrupted),
            ProbeError::Source(SourceError::Interrupted)
        );
        assert_eq!(
            map_ffmpeg_error(FfmpegError::InvalidData),
            ProbeError::Unreadable(FfmpegError::InvalidData.to_string())
        );
        assert_eq!(
            map_ffmpeg_error(FfmpegError::TooManyStreams),
            ProbeError::Unreadable(FfmpegError::TooManyStreams.to_string())
        );
    }

    #[test]
    fn probes_sample_clips_and_reports_errors() {
        let source = MemorySource::new()
            .with_file("sdr.mp4", H264_AAC_MP4.to_vec())
            .with_file("features.mkv", HEVC10_FEATURES_MKV.to_vec())
            .with_file("hdr10.mkv", HDR10_META_MKV.to_vec())
            .with_file("hlg.mkv", HLG_MKV.to_vec())
            .with_file("opus.ogg", OPUS_OGG.to_vec())
            .with_file("bad.mkv", b"not a media container".to_vec());
        let probe = FfmpegProbe;
        let interrupt = Interrupt::new();

        let sdr = probe.probe(&source, &vpath("sdr.mp4"), &interrupt).unwrap();
        assert_eq!(sdr.hdr, HdrKind::Sdr);

        let features = probe
            .probe(&source, &vpath("features.mkv"), &interrupt)
            .unwrap();
        assert_eq!(features.video_codec.as_deref(), Some("hevc"));
        assert!(features.duration.is_some());
        assert!(features.width.is_some());
        assert!(features.height.is_some());
        assert_eq!(features.hdr, HdrKind::Hdr10);
        assert_eq!(features.details_json, None);

        assert_eq!(
            probe
                .probe(&source, &vpath("hdr10.mkv"), &interrupt)
                .unwrap()
                .hdr,
            HdrKind::Hdr10
        );
        assert_eq!(
            probe
                .probe(&source, &vpath("hlg.mkv"), &interrupt)
                .unwrap()
                .hdr,
            HdrKind::Hlg
        );
        let audio = probe
            .probe(&source, &vpath("opus.ogg"), &interrupt)
            .unwrap();
        assert_eq!(audio.width, None);
        assert_eq!(audio.video_codec, None);

        assert_eq!(
            probe.probe(&source, &vpath("bad.mkv"), &interrupt),
            Err(ProbeError::Unreadable(FfmpegError::InvalidData.to_string()))
        );
        assert_eq!(
            probe.probe(&source, &vpath("missing.mkv"), &interrupt),
            Err(ProbeError::Source(SourceError::NotFound))
        );

        let triggered = Interrupt::new();
        triggered.trigger();
        assert_eq!(
            probe.probe(&source, &vpath("hdr10.mkv"), &triggered),
            Err(ProbeError::Source(SourceError::Interrupted))
        );

        let mismatch = probe_with_init(
            || {
                Err(FfmpegError::VersionMismatch {
                    library: "libavformat",
                    compiled: 62,
                    runtime: 61,
                })
            },
            &source,
            &vpath("hdr10.mkv"),
            &interrupt,
        );
        assert_eq!(
            mismatch,
            Err(ProbeError::Unreadable(
                FfmpegError::VersionMismatch {
                    library: "libavformat",
                    compiled: 62,
                    runtime: 61,
                }
                .to_string()
            ))
        );
    }
}
