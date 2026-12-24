//! Reads arbitrary text as a file's path. A crash here becomes a regression test in `koma-library`
//! (docs/testing/strategy.md).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|path: &str| {
    let name = koma_library::name::parse(path);
    let file = path.rsplit('/').next().unwrap_or_default();
    assert!(
        file.is_empty() || !name.title.is_empty(),
        "a file name always gives a title"
    );
});
