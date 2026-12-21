//! Decodes arbitrary bytes and parses them as SubRip subtitles. A crash here becomes a regression
//! test in `koma-subs` (docs/testing/strategy.md).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = koma_subs::text::decode(data) {
        std::hint::black_box(koma_subs::srt::parse(&text)).ok();
    }
});
