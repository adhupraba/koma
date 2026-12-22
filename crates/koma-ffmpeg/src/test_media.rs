//! The generated test clips (`tests/media/`, docs/testing/sample-media.md) held in memory, and fake sources.

use koma_core::fakes::MemoryRandomAccess;
use koma_core::{Interrupt, RandomAccess, SourceError};

/// AV1 and FLAC in Matroska.
pub(crate) const AV1_FLAC_MKV: &[u8] = include_bytes!("../tests/media/av1-flac.mkv");
/// PCM stereo in a custom channel order (FR, FL).
pub(crate) const CHANNELS_FR_FL_MOV: &[u8] = include_bytes!("../tests/media/channels-fr-fl.mov");
/// 1 s of H.264 in Matroska with centre chroma siting and no other colour code.
pub(crate) const CHROMA_CENTRE_MKV: &[u8] = include_bytes!("../tests/media/chroma-centre.mkv");
/// The Matroska clip's attached picture.
pub(crate) const COVER_PNG: &[u8] = include_bytes!("../tests/media/cover.png");
/// H.264 and AAC in MP4.
pub(crate) const H264_AAC_MP4: &[u8] = include_bytes!("../tests/media/h264-aac.mp4");
/// The MP4's streams in MPEG-TS.
pub(crate) const H264_AAC_TS: &[u8] = include_bytes!("../tests/media/h264-aac.ts");
/// 1 s of HEVC Main 10, BT.2020 and PQ, with mastering-display and content-light metadata, in Matroska.
pub(crate) const HDR10_META_MKV: &[u8] = include_bytes!("../tests/media/hdr10-meta.mkv");
/// HEVC Main 10, two audio streams, a subtitle, chapters and an attachment in Matroska.
pub(crate) const HEVC10_FEATURES_MKV: &[u8] = include_bytes!("../tests/media/hevc10-features.mkv");
/// 1 s of HEVC Main 10, BT.2020 and HLG, in Matroska.
pub(crate) const HLG_MKV: &[u8] = include_bytes!("../tests/media/hlg.mkv");
/// Opus in Ogg.
pub(crate) const OPUS_OGG: &[u8] = include_bytes!("../tests/media/opus.ogg");
/// 1 s of H.264 at 720 × 576, BT.601 (`bt470bg`) without a stated transfer, in MP4.
pub(crate) const SD601_MP4: &[u8] = include_bytes!("../tests/media/sd601.mp4");
/// The FLAC clip's audio as raw signed 16-bit little-endian samples.
pub(crate) const SINE_1000_500_S16LE_RAW: &[u8] =
    include_bytes!("../tests/media/sine-1000-500-s16le.raw");
/// DSD64 stereo in DSF.
pub(crate) const SQUARE_DSF: &[u8] = include_bytes!("../tests/media/square.dsf");
/// 257 subtitle streams, over the 256-stream limit.
pub(crate) const STREAMS_257_MKV: &[u8] = include_bytes!("../tests/media/streams-257.mkv");
/// 1 s of H.264 with an ASS subtitle stream and an attached font in Matroska.
pub(crate) const SUBS_ASS_FONT_MKV: &[u8] = include_bytes!("../tests/media/subs-ass-font.mkv");
/// 2 s of H.264 with the two bitmap subtitles of `subs-pgs.sup` as PGS, `VobSub` and DVB streams in Matroska.
pub(crate) const SUBS_BITMAP_MKV: &[u8] = include_bytes!("../tests/media/subs-bitmap.mkv");
/// 2 s of H.264 with a `mov_text` subtitle stream in MP4.
pub(crate) const SUBS_MOVTEXT_MP4: &[u8] = include_bytes!("../tests/media/subs-movtext.mp4");
/// A hand-written PGS stream, one segment per packet, with two bitmaps.
pub(crate) const SUBS_PGS_SUP: &[u8] = include_bytes!("../tests/media/subs-pgs.sup");

/// More packets than a test reads from any clip (the largest, `hevc10-features.mkv`, holds 211), so a test that reads
/// to the end of a file stops there and fails, instead of hanging, when the demuxer never reports the end.
pub(crate) const MAX_PACKETS: usize = 1000;
/// More frames than any clip decodes to, so a test that receives frames until the decoder gives something else stops
/// there and fails, instead of hanging, when the decoder never does.
pub(crate) const MAX_FRAMES: usize = 1000;

/// More reads than a test makes of any clip, so a reader that never gets to the end (its position stuck, say) meets an
/// error and the test fails instead of hanging.
const MAX_READS: usize = 1000;

/// The largest read [`FailingAfter`] serves.
const FAILING_AFTER_MAX_READ: usize = 4096;

/// A source over a copy of `bytes` and the interrupt that stops it. Reads after the first [`MAX_READS`] fail.
pub(crate) fn memory(bytes: &[u8]) -> (Box<dyn RandomAccess>, Interrupt) {
    let interrupt = Interrupt::new();
    let source = MemoryRandomAccess::new(bytes.to_vec(), interrupt.clone());
    (Box::new(Bounded(source, MAX_READS)), interrupt)
}

/// A source that serves the given number of reads and fails every later one with `TimedOut`.
struct Bounded(MemoryRandomAccess, usize);

impl RandomAccess for Bounded {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        self.1 = self.1.checked_sub(1).ok_or(SourceError::TimedOut)?;
        self.0.read_at(offset, buf)
    }

    fn size(&self) -> Option<u64> {
        self.0.size()
    }
}

/// A source that reads like [`memory`] but does not know its size.
pub(crate) struct Unsized(MemoryRandomAccess);

impl Unsized {
    /// A source over a copy of `bytes` without a size.
    pub(crate) fn new(bytes: &[u8]) -> Unsized {
        Unsized(MemoryRandomAccess::new(bytes.to_vec(), Interrupt::new()))
    }
}

impl RandomAccess for Unsized {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        self.0.read_at(offset, buf)
    }

    fn size(&self) -> Option<u64> {
        None
    }
}

/// A source whose every call panics.
pub(crate) struct Panicking;

impl RandomAccess for Panicking {
    fn read_at(&mut self, _offset: u64, _buf: &mut [u8]) -> Result<usize, SourceError> {
        panic!("Panicking::read_at");
    }

    fn size(&self) -> Option<u64> {
        panic!("Panicking::size");
    }
}

/// A source that serves at most 4 KiB per read, like [`FailingAfter`], and panics in every read that starts at or past its limit.
pub(crate) struct PanickingAfter(FailingAfter);

impl PanickingAfter {
    /// A source over a copy of `bytes` that panics from `limit` on.
    pub(crate) fn new(bytes: &[u8], limit: u64) -> PanickingAfter {
        PanickingAfter(FailingAfter::new(bytes, limit, SourceError::Panicked))
    }
}

impl RandomAccess for PanickingAfter {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        let result = self.0.read_at(offset, buf);
        assert_ne!(result, Err(SourceError::Panicked), "past the limit");
        result
    }

    fn size(&self) -> Option<u64> {
        self.0.size()
    }
}

/// A source that serves at most 4 KiB per read and fails every read at or past `limit`; a read that would cross
/// `limit` stops just before it. Unlike `MemoryRandomAccess::failing_at`, a seek cannot skip the failure.
pub(crate) struct FailingAfter {
    bytes: Vec<u8>,
    limit: u64,
    error: SourceError,
}

impl FailingAfter {
    /// A source over a copy of `bytes` that fails with `error` from `limit` on.
    pub(crate) fn new(bytes: &[u8], limit: u64, error: SourceError) -> FailingAfter {
        FailingAfter {
            bytes: bytes.to_vec(),
            limit,
            error,
        }
    }
}

impl RandomAccess for FailingAfter {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        if offset >= self.limit {
            return Err(self.error);
        }
        let room = usize::try_from(self.limit - offset).unwrap();
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = buf
            .len()
            .min(rest.len())
            .min(room)
            .min(FAILING_AFTER_MAX_READ);
        buf[..count].copy_from_slice(&rest[..count]);
        Ok(count)
    }

    fn size(&self) -> Option<u64> {
        u64::try_from(self.bytes.len()).ok()
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    #[test]
    fn memory_serves_a_clip() {
        let (mut source, interrupt) = memory(H264_AAC_MP4);
        let mut head = [0_u8; 8];
        assert_eq!(source.read_at(0, &mut head), Ok(8));
        assert_eq!(&head[4..], b"ftyp");
        assert_eq!(source.size(), Some(66_694));
        interrupt.trigger();
        assert_eq!(source.read_at(0, &mut head), Err(SourceError::Interrupted));
    }

    #[test]
    fn memory_serves_a_bounded_number_of_reads() {
        let (mut source, _) = memory(b"abc");
        let mut buf = [0_u8; 3];
        for _ in 0..MAX_READS {
            assert_eq!(source.read_at(0, &mut buf), Ok(3));
        }
        assert_eq!(source.read_at(0, &mut buf), Err(SourceError::TimedOut));
    }

    #[test]
    fn every_clip_is_included() {
        let sizes = [
            AV1_FLAC_MKV.len(),
            CHANNELS_FR_FL_MOV.len(),
            CHROMA_CENTRE_MKV.len(),
            COVER_PNG.len(),
            H264_AAC_MP4.len(),
            H264_AAC_TS.len(),
            HDR10_META_MKV.len(),
            HEVC10_FEATURES_MKV.len(),
            HLG_MKV.len(),
            OPUS_OGG.len(),
            SD601_MP4.len(),
            SINE_1000_500_S16LE_RAW.len(),
            SQUARE_DSF.len(),
            STREAMS_257_MKV.len(),
            SUBS_ASS_FONT_MKV.len(),
            SUBS_BITMAP_MKV.len(),
            SUBS_MOVTEXT_MP4.len(),
            SUBS_PGS_SUP.len(),
        ];
        assert_eq!(
            sizes,
            [
                38_430, 3_925, 13_914, 2_249, 66_694, 80_840, 22_130, 103_994, 19_464, 1_929,
                42_989, 192_000, 16_476, 44_699, 128_197, 44_997, 41_487, 480
            ]
        );
    }

    #[test]
    fn unsized_reads_without_a_size() {
        let mut source = Unsized::new(b"abc");
        let mut buf = [0_u8; 4];
        assert_eq!(source.read_at(1, &mut buf), Ok(2));
        assert_eq!(&buf[..2], b"bc");
        assert_eq!(source.size(), None);
    }

    #[test]
    fn panicking_panics() {
        assert!(catch_unwind(AssertUnwindSafe(|| Panicking.read_at(0, &mut [0_u8; 4]))).is_err());
        assert!(catch_unwind(|| Panicking.size()).is_err());
    }

    #[test]
    fn failing_after_fails_at_its_limit() {
        let bytes: Vec<u8> = (0..=255).cycle().take(10_000).collect();
        let mut source = FailingAfter::new(&bytes, 6_000, SourceError::TimedOut);
        let mut buf = vec![0_u8; 8_192];
        assert_eq!(source.size(), Some(10_000));
        assert_eq!(source.read_at(0, &mut buf), Ok(4_096));
        assert_eq!(buf[..4_096], bytes[..4_096]);
        assert_eq!(source.read_at(5_000, &mut buf), Ok(1_000));
        assert_eq!(buf[..1_000], bytes[5_000..6_000]);
        assert_eq!(source.read_at(6_000, &mut buf), Err(SourceError::TimedOut));
        assert_eq!(source.read_at(20_000, &mut buf), Err(SourceError::TimedOut));
        let mut whole = FailingAfter::new(&bytes, 20_000, SourceError::TimedOut);
        assert_eq!(whole.read_at(9_000, &mut buf), Ok(1_000));
        assert_eq!(whole.read_at(10_000, &mut buf), Ok(0));
        assert_eq!(whole.read_at(15_000, &mut buf), Ok(0));
    }
}
