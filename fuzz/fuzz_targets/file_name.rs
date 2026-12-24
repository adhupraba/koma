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
    assert!(
        name.year.is_none_or(|year| (1888..2040).contains(&year)),
        "a year is one that a film can have"
    );
    assert!(
        name.part.is_none_or(|part| (1..=9).contains(&part)),
        "a part has one digit and starts at 1"
    );
    assert!(
        name.episodes
            .is_none_or(|episodes| episodes.first <= episodes.last),
        "the episodes are in order"
    );
});
