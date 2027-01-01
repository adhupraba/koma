//! The answers of the compositor. The calls to libwayland are in the shim.

#[path = "wayland_shim.rs"]
#[allow(unsafe_code)]
// ADR-0019: wraps the live foreign Wayland display and surface handles for wp_presentation
mod wayland_shim;

pub use wayland_shim::Presentations;

/// What the compositor said about one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presented {
    /// The frame reached the display.
    Shown {
        /// The number given to [`Presentations::request`].
        frame: u64,
        /// When it was shown, on the compositor's presentation clock.
        time_ns: u64,
        /// The time until the next refresh of that display; 0 when the compositor cannot tell.
        refresh_ns: u64,
    },
    /// The frame was never shown.
    Discarded {
        /// The number given to [`Presentations::request`].
        frame: u64,
    },
}

/// A `presented` event: the seconds of its time arrive in two words.
fn shown(frame: u64, tv_sec_hi: u32, tv_sec_lo: u32, tv_nsec: u32, refresh: u32) -> Presented {
    let seconds = (u64::from(tv_sec_hi) << 32) + u64::from(tv_sec_lo);
    Presented::Shown {
        frame,
        time_ns: seconds
            .saturating_mul(1_000_000_000)
            .saturating_add(u64::from(tv_nsec)),
        refresh_ns: u64::from(refresh),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_a_time_become_nanoseconds() {
        assert_eq!(
            shown(7, 1, 2, 3, 6_060_606),
            Presented::Shown {
                frame: 7,
                time_ns: 4_294_967_298_000_000_003,
                refresh_ns: 6_060_606,
            }
        );
    }

    #[test]
    fn a_time_past_the_range_stays_at_its_end() {
        assert_eq!(
            shown(0, u32::MAX, 0, 0, 0),
            Presented::Shown {
                frame: 0,
                time_ns: u64::MAX,
                refresh_ns: 0,
            }
        );
    }
}
