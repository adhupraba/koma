//! The generated test clips of `koma-ffmpeg` (docs/testing/sample-media.md), opened from memory.

use koma_core::fakes::MemoryRandomAccess;
use koma_core::{Interrupt, SourceId, VPath};
use koma_ffmpeg::{Demuxer, MediaInfo};

/// H.264 and AAC in MP4: 2 s, 50 pictures, a keyframe each second.
pub(crate) const H264_AAC_MP4: &[u8] = include_bytes!("../../koma-ffmpeg/tests/media/h264-aac.mp4");
/// The MP4's streams in MPEG-TS.
pub(crate) const H264_AAC_TS: &[u8] = include_bytes!("../../koma-ffmpeg/tests/media/h264-aac.ts");
/// HEVC Main 10, two audio streams, a subtitle, chapters and an attachment in Matroska.
pub(crate) const HEVC10_FEATURES_MKV: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/hevc10-features.mkv");

/// A demuxer over a copy of `clip`.
pub(crate) fn demuxer(clip: &[u8]) -> Demuxer {
    koma_ffmpeg::init().unwrap();
    let interrupt = Interrupt::new();
    let source = MemoryRandomAccess::new(clip.to_vec(), interrupt.clone());
    Demuxer::open(Box::new(source), interrupt).unwrap()
}

/// What `clip` says about itself.
pub(crate) fn info(clip: &[u8]) -> MediaInfo {
    demuxer(clip).info().clone()
}

/// The path of a file called `name`.
pub(crate) fn path(name: &str) -> VPath {
    VPath::new(SourceId(1), name).unwrap()
}
