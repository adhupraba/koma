//! Which source can be used (D17 of the plan of step 11, pull request 7). Plain state: what a look at a root found and
//! how long looks and listings have been running. The time is passed in.

use std::time::{Duration, Instant};

use koma_core::{RootLook, ScanNow, SourceId, SourceNow, SourceState, SourcesNow};

/// A look that has been running this long makes its source away.
pub const LONGEST_LOOK: Duration = Duration::from_secs(10);

/// A scan is stuck when one listing has been running this long.
pub const LONGEST_LISTING: Duration = Duration::from_secs(30);

/// Setting up a recursive folder watcher may take this long before the source counts as away.
pub const LONGEST_WATCH: Duration = Duration::from_mins(1);

/// Another device under a root counts at most this often: some file systems may give a new number each time.
pub const BETWEEN_REPLACEMENTS: Duration = Duration::from_hours(1);

/// A call that a watch thread makes outside a look, and that can hang in a dead mount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchCall {
    /// Listing one folder for the Files page.
    List,
    /// Setting up the recursive folder watcher.
    Watch,
}

/// What the end of a look means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// Nothing that asks for work.
    AsBefore,
    /// The source can be used again, or for the first time.
    Back,
    /// Another device lies at the root; told at most once an hour.
    Replaced,
}

struct Known {
    id: SourceId,
    /// What the last look that ended found.
    state: SourceState,
    has_files: bool,
    hourly: bool,
    busy: Option<(Instant, Duration)>,
    /// The device of the watched folder.
    device: Option<u64>,
    replaced_at: Option<Instant>,
    slow_back_at: Option<Instant>,
}

impl Known {
    fn new(id: SourceId) -> Known {
        Known {
            id,
            state: SourceState::Checking,
            has_files: false,
            hourly: false,
            busy: None,
            device: None,
            replaced_at: None,
            slow_back_at: None,
        }
    }

    fn state(&self, now: Instant) -> SourceState {
        if self
            .busy
            .is_some_and(|(since, limit)| now.saturating_duration_since(since) >= limit)
        {
            SourceState::Away
        } else {
            self.state
        }
    }

    fn may_count(at: Option<Instant>, now: Instant) -> bool {
        at.is_none_or(|since| now.saturating_duration_since(since) >= BETWEEN_REPLACEMENTS)
    }
}

/// The states of all sources. A source that it was not told of is ignored.
#[derive(Default)]
pub struct SourceStates {
    sources: Vec<Known>,
    scanning: Option<SourceId>,
    listing_since: Option<Instant>,
    revision: u64,
}

impl SourceStates {
    /// The sources there are, in the order in which [`SourceStates::all`] gives them. What is known of one that stays is
    /// kept.
    pub fn set_sources(&mut self, sources: &[SourceId]) {
        let mut old = std::mem::take(&mut self.sources);
        self.sources = sources
            .iter()
            .map(|&id| match old.iter().position(|known| known.id == id) {
                Some(index) => old.swap_remove(index),
                None => Known::new(id),
            })
            .collect();
    }

    /// A look at the root of `source` begins.
    pub fn look_begins(&mut self, source: SourceId, now: Instant) {
        if let Some(known) = self.known(source) {
            known.busy = Some((now, LONGEST_LOOK));
        }
    }

    /// A watch thread begins a call other than a look. If it hangs past its limit, the source counts as Away.
    pub fn call_begins(&mut self, source: SourceId, call: WatchCall, now: Instant) {
        let limit = match call {
            WatchCall::List => LONGEST_LISTING,
            WatchCall::Watch => LONGEST_WATCH,
        };
        if let Some(known) = self.known(source) {
            known.busy = Some((now, limit));
        }
    }

    /// The call of [`SourceStates::call_begins`] came back.
    pub fn call_ended(&mut self, source: SourceId) {
        if let Some(known) = self.known(source) {
            known.busy = None;
        }
    }

    /// The look ended, with `None` when the root cannot be listed.
    pub fn look_ended(&mut self, source: SourceId, look: Option<RootLook>, now: Instant) -> Seen {
        let Some(known) = self.known(source) else {
            return Seen::AsBefore;
        };
        let last = known.state;
        let before = known.state(now);
        known.busy = None;
        let Some(look) = look else {
            known.state = SourceState::Away;
            return Seen::AsBefore;
        };
        if look.empty && known.has_files {
            known.state = SourceState::Empty;
            return Seen::AsBefore;
        }
        known.state = SourceState::Connected;
        if last != SourceState::Connected {
            known.device = look.device;
            return Seen::Back;
        }
        if before != SourceState::Connected {
            if look.device != known.device {
                if Known::may_count(known.replaced_at, now) {
                    known.device = look.device;
                    known.replaced_at = Some(now);
                    return Seen::Back;
                }
                return Seen::AsBefore;
            }
            if Known::may_count(known.slow_back_at, now) {
                known.slow_back_at = Some(now);
                return Seen::Back;
            }
            return Seen::AsBefore;
        }
        if look.device != known.device && Known::may_count(known.replaced_at, now) {
            known.device = look.device;
            known.replaced_at = Some(now);
            return Seen::Replaced;
        }
        Seen::AsBefore
    }

    /// Whether the library knows files of `source`. It counts from the next look on: a new folder that a scan has just
    /// found files in is not empty because an earlier look found it so.
    pub fn set_has_files(&mut self, source: SourceId, has_files: bool) {
        if let Some(known) = self.known(source) {
            known.has_files = has_files;
        }
    }

    /// It cannot be watched completely and is scanned every hour.
    pub fn set_hourly(&mut self, source: SourceId, hourly: bool) {
        if let Some(known) = self.known(source) {
            known.hourly = hourly;
        }
    }

    /// The source that is scanned now.
    pub fn set_scanning(&mut self, source: Option<SourceId>) {
        self.scanning = source;
        self.listing_since = None;
    }

    /// The scan begins to list one folder.
    pub fn listing_begins(&mut self, now: Instant) {
        self.listing_since = Some(now);
    }

    /// The listing came back.
    pub fn listing_ended(&mut self) {
        self.listing_since = None;
    }

    /// Whether `source` can be used.
    #[must_use]
    pub fn state(&self, source: SourceId, now: Instant) -> SourceState {
        self.sources
            .iter()
            .find(|known| known.id == source)
            .map_or(SourceState::Checking, |known| known.state(now))
    }

    /// For the interface. Each call gives a higher revision.
    pub fn all(&mut self, now: Instant) -> SourcesNow {
        self.revision += 1;
        let hangs = self
            .listing_since
            .is_some_and(|since| now.saturating_duration_since(since) >= LONGEST_LISTING);
        let sources = self
            .sources
            .iter()
            .map(|known| {
                let state = known.state(now);
                let scan = if self.scanning != Some(known.id) {
                    ScanNow::No
                } else if hangs || state == SourceState::Away {
                    ScanNow::Stuck
                } else {
                    ScanNow::Runs
                };
                SourceNow {
                    id: known.id,
                    state,
                    scan,
                    hourly: known.hourly,
                }
            })
            .collect();
        SourcesNow {
            revision: self.revision,
            sources,
        }
    }

    fn known(&mut self, source: SourceId) -> Option<&mut Known> {
        self.sources.iter_mut().find(|known| known.id == source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEVEN: SourceId = SourceId(7);
    const THREE: SourceId = SourceId(3);
    const FIVE: SourceId = SourceId(5);

    const EMPTY: RootLook = RootLook {
        empty: true,
        device: Some(40),
    };

    // As `look_ended` takes it.
    #[allow(clippy::unnecessary_wraps)]
    fn on(device: u64) -> Option<RootLook> {
        Some(RootLook {
            empty: false,
            device: Some(device),
        })
    }

    /// Times of a test: `at(0)` is its start, the other numbers are seconds after it.
    fn clock() -> impl Fn(u64) -> Instant {
        let start = Instant::now();
        move |seconds| start + Duration::from_secs(seconds)
    }

    fn just_before(time: Instant) -> Instant {
        time.checked_sub(Duration::from_millis(1)).unwrap()
    }

    fn states() -> SourceStates {
        let mut states = SourceStates::default();
        states.set_sources(&[SEVEN, THREE, FIVE]);
        states
    }

    fn look(states: &mut SourceStates, found: Option<RootLook>, now: Instant) -> Seen {
        states.look_begins(SEVEN, now);
        states.look_ended(SEVEN, found, now)
    }

    fn now_of(states: &mut SourceStates, source: SourceId, now: Instant) -> SourceNow {
        *states
            .all(now)
            .sources
            .iter()
            .find(|one| one.id == source)
            .unwrap()
    }

    #[test]
    fn the_first_look_counts_as_back() {
        let at = clock();
        let mut states = states();
        assert_eq!(states.state(SEVEN, at(0)), SourceState::Checking);
        assert_eq!(look(&mut states, on(40), at(0)), Seen::Back);
        assert_eq!(states.state(SEVEN, at(0)), SourceState::Connected);
        assert_eq!(look(&mut states, on(40), at(30)), Seen::AsBefore);
        // A root that cannot be listed, and listed again.
        assert_eq!(look(&mut states, None, at(60)), Seen::AsBefore);
        assert_eq!(states.state(SEVEN, at(60)), SourceState::Away);
        assert_eq!(look(&mut states, on(40), at(90)), Seen::Back);
        // The others were not looked at.
        assert_eq!(states.state(THREE, at(90)), SourceState::Checking);
    }

    #[test]
    fn an_empty_root_with_known_files_is_empty() {
        let at = clock();
        let mut states = states();
        states.set_has_files(SEVEN, true);
        assert_eq!(look(&mut states, Some(EMPTY), at(0)), Seen::AsBefore);
        assert_eq!(states.state(SEVEN, at(0)), SourceState::Empty);
        assert_eq!(look(&mut states, on(40), at(30)), Seen::Back);
        assert_eq!(states.state(SEVEN, at(30)), SourceState::Connected);
    }

    #[test]
    fn an_empty_new_folder_is_connected() {
        let at = clock();
        let mut states = states();
        assert_eq!(look(&mut states, Some(EMPTY), at(0)), Seen::Back);
        assert_eq!(states.state(SEVEN, at(0)), SourceState::Connected);
        // A scan found files that were copied in after that look.
        states.set_has_files(SEVEN, true);
        assert_eq!(states.state(SEVEN, at(1)), SourceState::Connected);
        assert_eq!(look(&mut states, on(40), at(30)), Seen::AsBefore);
    }

    #[test]
    fn a_look_that_hangs_makes_it_away() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));
        states.look_begins(SEVEN, at(30));
        assert_eq!(
            states.state(SEVEN, just_before(at(40))),
            SourceState::Connected
        );
        assert_eq!(states.state(SEVEN, at(40)), SourceState::Away);
        assert_eq!(now_of(&mut states, SEVEN, at(40)).state, SourceState::Away);
        assert_eq!(states.look_ended(SEVEN, on(40), at(100)), Seen::Back);
        assert_eq!(states.state(SEVEN, at(100)), SourceState::Connected);
    }

    #[test]
    fn a_scan_of_a_source_that_hangs_is_stuck() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));
        states.set_scanning(Some(SEVEN));
        assert_eq!(now_of(&mut states, SEVEN, at(1)).scan, ScanNow::Runs);
        assert_eq!(now_of(&mut states, THREE, at(1)).scan, ScanNow::No);
        states.look_begins(SEVEN, at(30));
        assert_eq!(now_of(&mut states, SEVEN, at(40)).scan, ScanNow::Stuck);
        states.set_scanning(None);
        assert_eq!(now_of(&mut states, SEVEN, at(40)).scan, ScanNow::No);
    }

    #[test]
    fn a_listing_that_hangs_is_stuck_although_the_root_answers() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));
        states.set_scanning(Some(SEVEN));
        // Many short listings take longer together.
        for second in 0..40 {
            states.listing_begins(at(second * 2));
            states.listing_ended();
        }
        assert_eq!(now_of(&mut states, SEVEN, at(80)).scan, ScanNow::Runs);
        states.listing_begins(at(100));
        let before = now_of(&mut states, SEVEN, just_before(at(130)));
        assert_eq!(before.scan, ScanNow::Runs);
        let hung = now_of(&mut states, SEVEN, at(130));
        assert_eq!(
            (hung.state, hung.scan),
            (SourceState::Connected, ScanNow::Stuck)
        );
        states.listing_ended();
        assert_eq!(now_of(&mut states, SEVEN, at(131)).scan, ScanNow::Runs);
        // The next scan does not inherit a listing that never came back.
        states.listing_begins(at(131));
        states.set_scanning(Some(THREE));
        assert_eq!(now_of(&mut states, THREE, at(200)).scan, ScanNow::Runs);
    }

    #[test]
    fn each_snapshot_has_a_higher_revision() {
        let at = clock();
        let mut states = states();
        states.set_hourly(THREE, true);
        let first = states.all(at(0));
        let second = states.all(at(0));
        assert!(second.revision > first.revision);
        assert_eq!(second.sources, first.sources);
        let ids: Vec<SourceId> = first.sources.iter().map(|one| one.id).collect();
        assert_eq!(ids, [SEVEN, THREE, FIVE]);
        let hourly: Vec<bool> = first.sources.iter().map(|one| one.hourly).collect();
        assert_eq!(hourly, [false, true, false]);
    }

    #[test]
    fn new_sources_keep_what_is_known_of_the_others() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));
        states.set_sources(&[FIVE, SourceId(9), SEVEN]);
        let all = states.all(at(1)).sources;
        let found: Vec<(SourceId, SourceState)> =
            all.iter().map(|one| (one.id, one.state)).collect();
        assert_eq!(
            found,
            [
                (FIVE, SourceState::Checking),
                (SourceId(9), SourceState::Checking),
                (SEVEN, SourceState::Connected),
            ]
        );
    }

    #[test]
    fn a_late_look_of_a_removed_source_is_ignored() {
        let at = clock();
        let mut states = states();
        states.look_begins(SEVEN, at(0));
        states.set_sources(&[THREE]);
        assert_eq!(states.look_ended(SEVEN, on(40), at(1)), Seen::AsBefore);
        assert_eq!(states.state(SEVEN, at(1)), SourceState::Checking);
        assert_eq!(states.all(at(1)).sources.len(), 1);
    }

    #[test]
    fn another_device_is_replaced() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));
        assert_eq!(look(&mut states, on(41), at(30)), Seen::Replaced);
        assert_eq!(look(&mut states, on(41), at(7_000)), Seen::AsBefore);
    }

    #[test]
    fn a_device_that_changes_each_time_counts_once_an_hour() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(0), at(0));
        let replaced: Vec<u64> = (1..=300)
            .filter(|&number| look(&mut states, on(number), at(number * 30)) == Seen::Replaced)
            .collect();
        // At 30 s, an hour after that, and an hour after that.
        assert_eq!(replaced, [1, 121, 241]);
    }

    #[test]
    fn a_change_of_device_within_the_hour_is_made_up_for() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));
        assert_eq!(look(&mut states, on(41), at(30)), Seen::Replaced);
        assert_eq!(look(&mut states, on(42), at(600)), Seen::AsBefore);
        assert_eq!(
            look(&mut states, on(42), just_before(at(3_630))),
            Seen::AsBefore
        );
        assert_eq!(look(&mut states, on(42), at(3_630)), Seen::Replaced);
    }

    #[test]
    fn a_slow_source_is_back_at_most_once_an_hour() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));

        // 120 looks of 11 s each, starting every 30 s, all on the same device.
        let mut backs = Vec::new();
        for index in 1..=120_u64 {
            let start = index * 30;
            states.look_begins(SEVEN, at(start));
            if states.look_ended(SEVEN, on(40), at(start + 11)) == Seen::Back {
                backs.push(index);
            }
        }
        // Only at look 1 (end at 41 s), then not until 3,641 s (look 121).
        assert_eq!(backs, [1]);

        // Boundary just before and at one hour after the first slow Back (at 41 s).
        states.look_begins(SEVEN, at(3_629));
        assert_eq!(
            states.look_ended(SEVEN, on(40), just_before(at(3_641))),
            Seen::AsBefore
        );
        states.look_begins(SEVEN, at(3_630));
        assert_eq!(states.look_ended(SEVEN, on(40), at(3_641)), Seen::Back);

        // A look that actually failed (Away) returns Back immediately even within the hour.
        assert_eq!(look(&mut states, None, at(3_670)), Seen::AsBefore);
        assert_eq!(states.state(SEVEN, at(3_670)), SourceState::Away);
        assert_eq!(look(&mut states, on(40), at(3_700)), Seen::Back);
    }

    #[test]
    fn a_slow_source_with_a_new_device_is_also_bounded() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));

        states.look_begins(SEVEN, at(30));
        assert_eq!(states.look_ended(SEVEN, on(41), at(41)), Seen::Back);

        states.look_begins(SEVEN, at(60));
        assert_eq!(states.look_ended(SEVEN, on(42), at(71)), Seen::AsBefore);
        // Old device (41) was kept because the change within the hour was suppressed.
        assert_eq!(look(&mut states, on(41), at(90)), Seen::AsBefore);

        states.look_begins(SEVEN, at(3_630));
        assert_eq!(
            states.look_ended(SEVEN, on(42), just_before(at(3_641))),
            Seen::AsBefore
        );
        states.look_begins(SEVEN, at(3_630));
        assert_eq!(states.look_ended(SEVEN, on(42), at(3_641)), Seen::Back);
        // After the next hour, a fast look on 42 returns AsBefore only if known.device was updated to 42.
        assert_eq!(look(&mut states, on(42), at(7_241)), Seen::AsBefore);
        assert_eq!(look(&mut states, on(41), at(7_242)), Seen::Replaced);
    }

    #[test]
    fn a_slow_source_on_the_same_device_then_a_new_device_is_reported() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));

        // Slow look on the same device uses slow_back_at.
        states.look_begins(SEVEN, at(30));
        assert_eq!(states.look_ended(SEVEN, on(40), at(41)), Seen::Back);

        // Slow look on a different device uses replaced_at, not slow_back_at.
        states.look_begins(SEVEN, at(60));
        assert_eq!(states.look_ended(SEVEN, on(41), at(71)), Seen::Back);
        assert_eq!(look(&mut states, on(41), at(90)), Seen::AsBefore);
    }

    #[test]
    fn a_watch_call_that_hangs_makes_the_source_away() {
        let at = clock();
        let mut states = states();
        look(&mut states, on(40), at(0));
        states.set_scanning(Some(SEVEN));

        states.call_begins(SEVEN, WatchCall::List, at(10));
        assert_eq!(
            states.state(SEVEN, just_before(at(40))),
            SourceState::Connected
        );
        assert_eq!(states.state(SEVEN, at(40)), SourceState::Away);
        assert_eq!(now_of(&mut states, SEVEN, at(40)).scan, ScanNow::Stuck);
        states.call_ended(SEVEN);
        assert_eq!(states.state(SEVEN, at(40)), SourceState::Connected);
        assert_eq!(now_of(&mut states, SEVEN, at(40)).scan, ScanNow::Runs);

        states.call_begins(SEVEN, WatchCall::Watch, at(50));
        assert_eq!(
            states.state(SEVEN, just_before(at(110))),
            SourceState::Connected
        );
        assert_eq!(states.state(SEVEN, at(110)), SourceState::Away);
        states.call_ended(SEVEN);
        assert_eq!(states.state(SEVEN, at(110)), SourceState::Connected);

        // Unknown source is ignored.
        states.look_begins(SourceId(99), at(0));
        states.set_has_files(SourceId(99), true);
        states.set_hourly(SourceId(99), true);
        states.call_begins(SourceId(99), WatchCall::List, at(0));
        states.call_ended(SourceId(99));
        assert_eq!(states.state(SourceId(99), at(100)), SourceState::Checking);
    }
}
