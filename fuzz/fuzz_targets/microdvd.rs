//! Decodes arbitrary bytes and parses them as MicroDVD subtitles both with the file's own frame rate
//! and with a 25 fps fallback. A crash here becomes a regression test in `koma-subs`
//! (docs/testing/strategy.md).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = koma_subs::text::decode(data) {
        std::hint::black_box(koma_subs::microdvd::parse(&text)).ok();
        std::hint::black_box(koma_subs::microdvd::parse_with_frame_rate(&text, 25.0)).ok();
    }
});
