//! Parses arbitrary bytes as a Kodi-style NFO file. A crash here becomes a regression test in `koma-metadata`
//! (ADR-0026, docs/testing/strategy.md).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = koma_metadata::parse_nfo(data);
});
