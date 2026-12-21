//! Decodes arbitrary bytes as subtitle text with `koma_subs::text::decode`. A crash here becomes a
//! regression test in `koma-subs` (docs/testing/strategy.md).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    std::hint::black_box(koma_subs::text::decode(data)).ok();
});
