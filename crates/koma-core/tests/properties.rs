//! Property tests of `koma-core`'s pure logic.

use koma_core::{MediaTime, TimeBase};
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
