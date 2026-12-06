//! Property tests of `koma-core`'s pure logic.

// Test-only crate: the strategy helpers below are not `#[test]` functions, so Clippy's `allow-unwrap-in-tests` does
// not reach them, and an unwrap on a generated value is how a property test reports an impossible input.
#![allow(clippy::unwrap_used)]

use koma_core::{MediaTime, Playable, Segment, SourceId, TimeBase, VPath};
use proptest::prelude::*;

proptest! {
    #[test]
    fn ticks_survive_a_round_trip(
        ticks in -(1i64 << 32)..(1i64 << 32),
        num in 1i32..=1001,
        den in 1000i32..=1_000_000,
    ) {
        let base = TimeBase::new(num, den).unwrap();
        let time = MediaTime::from_ticks(ticks, base).unwrap();
        prop_assert_eq!(time.to_ticks(base), Some(ticks));
    }
}

/// One to five segments, each starting within the first 1 000 s of its file and lasting 1 ns to 1 000 s.
fn segments() -> impl Strategy<Value = Vec<Segment>> {
    prop::collection::vec((0i64..1_000_000_000_000, 1i64..1_000_000_000_000), 1..=5).prop_map(
        |parts| {
            parts
                .into_iter()
                .map(|(start, length)| Segment {
                    location: VPath::new(SourceId(1), "a.mkv").unwrap(),
                    start: MediaTime::from_nanos(start),
                    end: MediaTime::from_nanos(start + length),
                })
                .collect()
        },
    )
}

/// A playable and a time inside it, ends included.
fn playable_and_time() -> impl Strategy<Value = (Playable, MediaTime)> {
    segments().prop_flat_map(|segments| {
        let playable = Playable::new(segments, vec![], vec![]).unwrap();
        let duration = playable.duration().as_nanos();
        (
            Just(playable),
            (0..=duration).prop_map(MediaTime::from_nanos),
        )
    })
}

proptest! {
    #[test]
    fn playable_time_of_locate_is_identity((playable, time) in playable_and_time()) {
        let located = playable.locate(time);
        prop_assert_eq!(playable.playable_time(located.segment, located.file_time), Some(time));
    }

    #[test]
    fn offsets_add_up(segments in segments()) {
        let playable = Playable::new(segments, vec![], vec![]).unwrap();
        let mut expected = MediaTime::ZERO;
        for (index, segment) in playable.segments().iter().enumerate() {
            prop_assert_eq!(playable.segment_start(index), Some(expected));
            expected = expected.checked_add(segment.end.checked_sub(segment.start).unwrap()).unwrap();
        }
        prop_assert_eq!(playable.duration(), expected);
    }
}
