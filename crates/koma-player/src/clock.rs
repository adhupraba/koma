//! The clocks that say what is due: the sound's, or the system's without sound.

use std::sync::{Arc, Mutex};

use koma_audio::{ClockReader, Position};
use koma_core::{MediaTime, Speed};

use crate::worker::{lock, try_lock};

/// The clock without sound. Instants are nanoseconds of the player's clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SystemClock {
    epoch: u32,
    /// The position at `since`, or the one it stands at.
    media: MediaTime,
    /// The instant it has been running from.
    since: Option<i64>,
    speed: Speed,
}

impl SystemClock {
    /// A clock that stands at `media`.
    pub(crate) fn new(epoch: u32, media: MediaTime, speed: Speed) -> Self {
        Self {
            epoch,
            media,
            since: None,
            speed,
        }
    }

    /// Starts or stops it at the instant `at`.
    pub(crate) fn run(&mut self, at: i64, running: bool) {
        if running != self.since.is_some() {
            self.media = self.position(at).media;
            self.since = running.then_some(at);
        }
    }

    /// Goes on at another speed from the instant `at`.
    pub(crate) fn set_speed(&mut self, at: i64, speed: Speed) {
        self.media = self.position(at).media;
        self.since = self.since.map(|since| since.max(at));
        self.speed = speed;
    }

    /// The position at the instant `at`, or where it started if that is earlier.
    pub(crate) fn position(&self, at: i64) -> Position {
        let ran = self
            .since
            .map_or(0, |since| at.saturating_sub(since).max(0));
        let media = i128::from(self.media.as_nanos())
            + i128::from(ran) * i128::from(self.speed.thousandths()) / 1_000;
        Position {
            epoch: self.epoch,
            media: MediaTime::from_nanos(i64::try_from(media).unwrap_or(i64::MAX)),
        }
    }
}

/// The clock that counts.
#[derive(Clone)]
pub(crate) enum Clock {
    /// Without sound.
    System(SystemClock),
    /// With sound: what the device plays.
    Sound(ClockReader),
}

/// The clock that counts, set by the engine and read by the other threads, each through its own [`LocalClock`].
pub(crate) struct SharedClock {
    /// The clock and its number, which rises with each change.
    current: Mutex<(u64, Clock)>,
}

impl SharedClock {
    pub(crate) fn new(clock: Clock) -> Self {
        Self {
            current: Mutex::new((0, clock)),
        }
    }

    /// Makes `clock` the one that counts.
    pub(crate) fn set(&self, clock: Clock) {
        let mut current = lock(&self.current);
        *current = (current.0 + 1, clock);
    }
}

/// One thread's copy of the [`SharedClock`]. It never waits: while another thread holds the lock, the copy counts.
pub(crate) struct LocalClock {
    shared: Arc<SharedClock>,
    number: u64,
    clock: Clock,
}

impl LocalClock {
    pub(crate) fn new(shared: Arc<SharedClock>) -> Self {
        let (number, clock) = lock(&shared.current).clone();
        Self {
            shared,
            number,
            clock,
        }
    }

    /// The position at the instant `at`; `None` before the sound has started.
    pub(crate) fn position(&mut self, at: i64) -> Option<Position> {
        if let Some(current) = try_lock(&self.shared.current)
            && current.0 != self.number
        {
            (self.number, self.clock) = current.clone();
        }
        match &mut self.clock {
            Clock::System(clock) => Some(clock.position(at)),
            Clock::Sound(clock) => clock.position(at),
        }
    }
}

#[cfg(test)]
mod tests {
    use koma_audio::{DeviceFormat, pipe};
    use koma_core::ChannelPosition;

    use super::*;

    const SECOND: i64 = 1_000_000_000;

    fn speed(thousandths: u16) -> Speed {
        Speed::new(thousandths).unwrap()
    }

    /// A clock of epoch 3 at 10 s.
    fn clock() -> SystemClock {
        let start = MediaTime::from_nanos(10 * SECOND);
        SystemClock::new(3, start, speed(1_000))
    }

    /// The media time in milliseconds.
    fn at(clock: &SystemClock, at: i64) -> i64 {
        let position = clock.position(at);
        assert_eq!(position.epoch, 3);
        position.media.as_millis()
    }

    #[test]
    fn a_new_clock_stands_still() {
        assert_eq!([0, SECOND, i64::MAX].map(|t| at(&clock(), t)), [10_000; 3]);
    }

    #[test]
    fn a_running_clock_follows_the_speed() {
        let mut clock = clock();
        clock.set_speed(0, speed(1_500));
        clock.run(5 * SECOND, true);
        assert_eq!(at(&clock, 5 * SECOND), 10_000);
        assert_eq!(at(&clock, 6 * SECOND), 11_500);
        // An instant before the start.
        assert_eq!(at(&clock, 4 * SECOND), 10_000);
        // Running already.
        clock.run(6 * SECOND, true);
        assert_eq!(at(&clock, 7 * SECOND), 13_000);
    }

    #[test]
    fn pauses_and_changes_of_speed_keep_the_position() {
        let mut clock = clock();
        clock.run(0, true);
        clock.set_speed(2 * SECOND, speed(500));
        assert_eq!(at(&clock, 2 * SECOND), 12_000);
        assert_eq!(at(&clock, 4 * SECOND), 13_000);
        clock.run(4 * SECOND, false);
        assert_eq!(at(&clock, 9 * SECOND), 13_000);
        // Standing already.
        clock.run(9 * SECOND, false);
        clock.set_speed(9 * SECOND, speed(2_000));
        assert_eq!(at(&clock, 10 * SECOND), 13_000);
        clock.run(10 * SECOND, true);
        assert_eq!(at(&clock, 11 * SECOND), 15_000);
    }

    #[test]
    fn a_change_of_speed_dated_back_does_not_jump() {
        let mut clock = clock();
        clock.run(2 * SECOND, true);
        clock.set_speed(SECOND, speed(2_000));
        assert_eq!(at(&clock, 2 * SECOND), 10_000);
        assert_eq!(at(&clock, 3 * SECOND), 12_000);
    }

    #[test]
    fn the_end_of_time_does_not_overflow() {
        let mut clock = clock();
        clock.set_speed(0, speed(2_000));
        clock.run(i64::MIN, true);
        assert_eq!(
            clock.position(i64::MAX).media,
            MediaTime::from_nanos(i64::MAX)
        );
    }

    #[test]
    fn each_thread_follows_the_shared_clock() {
        let shared = Arc::new(SharedClock::new(Clock::System(clock())));
        let mut local = LocalClock::new(shared.clone());
        assert_eq!(local.position(0), Some(clock().position(0)));

        let (mut writer, _renderer, reader, _controls) = pipe(&DeviceFormat {
            rate: 48_000,
            layout: vec![ChannelPosition::FrontLeft],
        });
        let sound = |epoch, media| {
            let media = MediaTime::from_nanos(media);
            Some(Position { epoch, media })
        };
        // While the engine sets the clock, the old one counts.
        let held = lock(&shared.current);
        assert_eq!(local.position(0), Some(clock().position(0)));
        drop(held);
        shared.set(Clock::Sound(reader));
        assert_eq!(local.position(0), None);
        writer.flush(7, MediaTime::from_nanos(500));
        assert_eq!(local.position(0), sound(7, 500));
        let held = lock(&shared.current);
        assert_eq!(local.position(0), sound(7, 500));
        drop(held);
        shared.set(Clock::System(clock()));
        assert_eq!(local.position(0), Some(clock().position(0)));
    }
}
