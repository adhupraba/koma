//! Builds `ProbeData` from arbitrary bytes (at most 64 streams and 2,000 chapters, the shapes the FFI layer
//! copies and more) and maps it to `MediaInfo`. A crash here becomes a regression test in `koma-ffmpeg`
//! (docs/testing/strategy.md).
#![no_main]

use koma_ffmpeg::fuzz::{ChapterData, ProbeData, RawColour, StreamData, map_probe};
use libfuzzer_sys::arbitrary::{Result, Unstructured};
use libfuzzer_sys::fuzz_target;

/// The most streams one input builds.
const MAX_STREAMS: usize = 64;
/// The most chapters one input builds: past the 1,000 the mapping accepts.
const MAX_CHAPTERS: usize = 2_000;
/// The most custom channel ids of a stream, as the FFI layer copies them.
const MAX_CHANNEL_IDS: usize = 64;

fuzz_target!(|data: &[u8]| {
    if let Ok(probe) = probe_data(&mut Unstructured::new(data)) {
        std::hint::black_box(map_probe(&probe)).ok();
    }
});

fn probe_data(input: &mut Unstructured<'_>) -> Result<ProbeData> {
    let start_time = input.arbitrary()?;
    let duration = input.arbitrary()?;
    let chapter_count = input.arbitrary()?;
    let chapters = (0..input.int_in_range(0..=MAX_CHAPTERS)?)
        .map(|_| chapter(input))
        .collect::<Result<_>>()?;
    let streams = (0..input.int_in_range(0..=MAX_STREAMS)?)
        .map(|_| stream(input))
        .collect::<Result<_>>()?;
    Ok(ProbeData {
        start_time,
        duration,
        chapter_count,
        chapters,
        streams,
    })
}

fn chapter(input: &mut Unstructured<'_>) -> Result<ChapterData> {
    Ok(ChapterData {
        time_base: input.arbitrary()?,
        start: input.arbitrary()?,
        title: input.arbitrary()?,
    })
}

/// A stream whose enumeration codes stay near FFmpeg's values, so the mapping's tables are reached, with every
/// other field arbitrary.
fn stream(input: &mut Unstructured<'_>) -> Result<StreamData> {
    Ok(StreamData {
        // `AVMediaType`: UNKNOWN (-1) to past NB (5).
        media_type: input.int_in_range(-1..=6)?,
        codec: input.arbitrary()?,
        time_base: input.arbitrary()?,
        start_time: input.arbitrary()?,
        duration: input.arbitrary()?,
        disposition: input.arbitrary()?,
        language: input.arbitrary()?,
        title: input.arbitrary()?,
        width: input.arbitrary()?,
        height: input.arbitrary()?,
        sample_aspect_ratio: input.arbitrary()?,
        frame_rate: input.arbitrary()?,
        // `AVPixelFormat` (or `AVSampleFormat`): NONE (-1) to past the last value.
        format: input.int_in_range(-1..=512)?,
        colour: RawColour {
            matrix: input.int_in_range(0..=255)?,
            range: input.int_in_range(0..=255)?,
            primaries: input.int_in_range(0..=255)?,
            transfer: input.int_in_range(0..=255)?,
            chroma: input.int_in_range(0..=255)?,
        },
        sample_rate: input.arbitrary()?,
        // `AVChannelOrder`: UNSPEC (0) to past AMBISONIC (3).
        channel_order: input.int_in_range(0..=4)?,
        channel_count: input.arbitrary()?,
        channel_mask: input.arbitrary()?,
        // `AVChannel`: NONE (-1) to past AMBISONIC_END (0x7ff).
        channel_ids: (0..input.int_in_range(0..=MAX_CHANNEL_IDS)?)
            .map(|_| input.int_in_range(-1..=0x800))
            .collect::<Result<_>>()?,
    })
}
