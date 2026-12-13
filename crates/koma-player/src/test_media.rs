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

/// Changes to the MPEG-TS clip, which is a row of packets of 188 bytes.
pub(crate) mod ts {
    use std::ops::RangeBounds;

    /// The packet ids of the clip's streams.
    pub(crate) const VIDEO: u16 = 0x100;
    pub(crate) const AUDIO: u16 = 0x101;

    const PACKET: usize = 188;

    fn pid(packet: &[u8]) -> u16 {
        u16::from_be_bytes([packet[1] & 0x1f, packet[2]])
    }

    /// The clip without the packets of one stream that start in these bytes.
    pub(crate) fn without(clip: &[u8], stream: u16, bytes: impl RangeBounds<usize>) -> Vec<u8> {
        let packets = clip.chunks(PACKET).enumerate();
        let kept =
            packets.filter(|(n, packet)| !bytes.contains(&(n * PACKET)) || pid(packet) != stream);
        kept.flat_map(|(_, packet)| packet).copied().collect()
    }

    /// The clip with all times moved by `first` seconds, and by `second` from its middle on.
    pub(crate) fn shifted(clip: &[u8], first: u64, second: u64) -> Vec<u8> {
        let mut clip = clip.to_vec();
        let middle = clip.len() / 2;
        for (n, packet) in clip.chunks_mut(PACKET).enumerate() {
            let by = if n * PACKET < middle { first } else { second } * 90_000;
            let (has_start, has_field) = (packet[1] & 0x40 != 0, packet[3] & 0x20 != 0);
            let mut at = 4;
            if has_field {
                let length = usize::from(packet[4]);
                if length > 6 && packet[5] & 0x10 != 0 {
                    shift_clock(&mut packet[6..12], by);
                }
                at += 1 + length;
            }
            if has_start && matches!(pid(packet), VIDEO | AUDIO) {
                // Each has a PTS, and some have a DTS too.
                shift_stamp(&mut packet[at + 9..at + 14], by);
                if packet[at + 7] >> 6 == 3 {
                    shift_stamp(&mut packet[at + 14..at + 19], by);
                }
            }
        }
        clip
    }

    /// A program clock reference: 33 bits of 90 kHz, and then others.
    fn shift_clock(field: &mut [u8], by: u64) {
        let old = field
            .iter()
            .fold(0, |sum, byte| sum << 8 | u64::from(*byte));
        let new = (old + (by << 15)).to_be_bytes();
        field.copy_from_slice(&new[2..]);
    }

    /// A PTS or DTS: 33 bits of 90 kHz in three groups, each followed by a set bit.
    fn shift_stamp(field: &mut [u8], by: u64) {
        let old = field
            .iter()
            .fold(0, |sum, byte| sum << 8 | u64::from(*byte));
        let time = (old >> 3 & 0x1_c000_0000) | (old >> 2 & 0x3fff_8000) | (old >> 1 & 0x7fff);
        let time = time + by;
        let mark = old & 0xf0_0000_0000 | 0x01_0001_0001;
        let new = (time & 0x1_c000_0000) << 3 | (time & 0x3fff_8000) << 2 | (time & 0x7fff) << 1;
        field.copy_from_slice(&(mark | new).to_be_bytes()[3..]);
    }
}
