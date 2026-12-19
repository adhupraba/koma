//! The readback ring state machine (step 5 design, section 7): the slots of the ring of mappable buffers through
//! which the histogram is read back without waiting.

/// The number of mappable buffers in the ring.
pub(crate) const RING_SLOTS: usize = 3;

/// What became of a slot's buffer mapping, as reported by the map callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The callback has not run yet.
    Pending,
    /// The buffer is mapped and its counts can be read.
    Mapped,
    /// The map request failed.
    Failed,
    /// The encoder was dropped without being submitted, so no mapping will happen.
    Abandoned,
}

/// The state of one slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// The buffer can take the next copy.
    Free,
    /// A copy and a map request were issued; the callback has not fired.
    InFlight { seq: u64, generation: u32 },
    /// The buffer is mapped and waits to be read.
    Ready { seq: u64, generation: u32 },
    /// The buffer is being read; it is returned with `release`.
    Taken,
}

/// The slots of the readback ring and the order they were acquired in. A fixed array and a counter: nothing is
/// allocated.
#[derive(Debug)]
pub(crate) struct Ring {
    slots: [Slot; RING_SLOTS],
    next_seq: u64,
}

impl Ring {
    /// A ring with every slot free.
    pub(crate) const fn new() -> Self {
        Self {
            slots: [Slot::Free; RING_SLOTS],
            next_seq: 0,
        }
    }

    /// Claims a free slot for a copy made for the tracker generation `generation`, or `None` when every slot is
    /// busy (the frame is then not counted).
    pub(crate) fn acquire(&mut self, generation: u32) -> Option<usize> {
        let index = self.slots.iter().position(|slot| *slot == Slot::Free)?;
        self.slots[index] = Slot::InFlight {
            seq: self.next_seq,
            generation,
        };
        self.next_seq += 1;
        Some(index)
    }

    /// Records the callback outcome of an in-flight slot: mapped becomes ready, failed or abandoned becomes free, and
    /// pending changes nothing. A slot that is not in flight is left alone, so a late or repeated callback cannot
    /// corrupt the state.
    pub(crate) fn observe(&mut self, slot: usize, outcome: Outcome) {
        if let Slot::InFlight { seq, generation } = self.slots[slot] {
            match outcome {
                Outcome::Pending => {}
                Outcome::Mapped => self.slots[slot] = Slot::Ready { seq, generation },
                Outcome::Failed | Outcome::Abandoned => self.slots[slot] = Slot::Free,
            }
        }
    }

    /// Takes the oldest ready slot (by acquisition order) and returns it with its generation. The slot stays taken
    /// until `release`.
    pub(crate) fn take_ready(&mut self) -> Option<(usize, u32)> {
        let (index, generation) = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| match *slot {
                Slot::Ready { seq, generation } => Some((seq, index, generation)),
                _ => None,
            })
            .min_by_key(|&(seq, ..)| seq)
            .map(|(_, index, generation)| (index, generation))?;
        self.slots[index] = Slot::Taken;
        Some((index, generation))
    }

    /// Returns a taken slot to the free state once its buffer is unmapped. A slot that is not taken is left alone.
    pub(crate) fn release(&mut self, slot: usize) {
        if self.slots[slot] == Slot::Taken {
            self.slots[slot] = Slot::Free;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Outcome, RING_SLOTS, Ring};

    fn full() -> (Ring, [usize; RING_SLOTS]) {
        let mut ring = Ring::new();
        let slots = [0, 1, 2].map(|g| ring.acquire(g).expect("a free slot"));
        (ring, slots)
    }

    #[test]
    fn acquires_free_slots_then_refuses() {
        let mut ring = Ring::new();
        let mut got = [0; RING_SLOTS];
        for slot in &mut got {
            *slot = ring.acquire(0).expect("a free slot");
        }
        got.sort_unstable();
        assert_eq!(got, [0, 1, 2]);
        assert_eq!(ring.acquire(0), None);
    }

    #[test]
    fn takes_ready_slots_oldest_first() {
        let mut ring = Ring::new();
        let a = ring.acquire(1).expect("a");
        let b = ring.acquire(2).expect("b");
        ring.observe(b, Outcome::Mapped);
        ring.observe(a, Outcome::Mapped);
        assert_eq!(ring.take_ready(), Some((a, 1)));
        assert_eq!(ring.take_ready(), Some((b, 2)));
        assert_eq!(ring.take_ready(), None);
    }

    #[test]
    fn oldest_first_holds_after_slots_are_reused() {
        let (mut ring, [s0, s1, s2]) = full();
        for s in [s0, s1, s2] {
            ring.observe(s, Outcome::Mapped);
        }
        assert_eq!(ring.take_ready(), Some((s0, 0)));
        ring.release(s0);
        // Slot s0 is reacquired as the newest; the older s1 and s2 still come first.
        assert_eq!(ring.acquire(3), Some(s0));
        ring.observe(s0, Outcome::Mapped);
        assert_eq!(ring.take_ready(), Some((s1, 1)));
        assert_eq!(ring.take_ready(), Some((s2, 2)));
        assert_eq!(ring.take_ready(), Some((s0, 3)));
    }

    #[test]
    fn pending_is_not_ready() {
        let mut ring = Ring::new();
        let a = ring.acquire(0).expect("a");
        ring.observe(a, Outcome::Pending);
        assert_eq!(ring.take_ready(), None);
        ring.observe(a, Outcome::Mapped);
        assert_eq!(ring.take_ready(), Some((a, 0)));
    }

    #[test]
    fn failed_and_abandoned_slots_become_free() {
        let (mut ring, [a, b, c]) = full();
        ring.observe(a, Outcome::Failed);
        ring.observe(b, Outcome::Abandoned);
        assert_eq!(ring.take_ready(), None);
        let first = ring.acquire(9).expect("first freed slot");
        let second = ring.acquire(9).expect("second freed slot");
        let mut freed = [first, second];
        freed.sort_unstable();
        let mut expected = [a, b];
        expected.sort_unstable();
        assert_eq!(freed, expected);
        assert_eq!(ring.acquire(9), None, "{c} is still in flight");
    }

    #[test]
    fn taken_slot_is_free_after_release() {
        let (mut ring, [a, _, _]) = full();
        ring.observe(a, Outcome::Mapped);
        assert_eq!(ring.take_ready(), Some((a, 0)));
        assert_eq!(ring.acquire(5), None, "a taken slot is not free yet");
        ring.release(a);
        assert_eq!(ring.acquire(5), Some(a));
    }

    #[test]
    fn generation_travels_with_the_slot() {
        let mut ring = Ring::new();
        let slot = ring.acquire(7).expect("slot");
        ring.observe(slot, Outcome::Mapped);
        assert_eq!(ring.take_ready(), Some((slot, 7)));
    }

    #[test]
    fn observe_outside_in_flight_is_ignored() {
        let (mut ring, [a, b, _]) = full();
        // A free slot: a late callback must not make it ready or in flight.
        ring.observe(a, Outcome::Failed);
        ring.observe(a, Outcome::Mapped);
        assert_eq!(ring.take_ready(), None);
        // A ready slot: a duplicate failure must not free it.
        ring.observe(b, Outcome::Mapped);
        ring.observe(b, Outcome::Failed);
        assert_eq!(ring.take_ready(), Some((b, 1)));
        // A taken slot: a late callback must not free it.
        ring.observe(b, Outcome::Abandoned);
        assert_eq!(ring.acquire(0), Some(a));
        assert_eq!(ring.acquire(0), None);
    }

    #[test]
    fn release_outside_taken_is_ignored() {
        let (mut ring, [a, b, c]) = full();
        ring.release(a); // in flight
        ring.observe(b, Outcome::Mapped);
        ring.release(b); // ready
        assert_eq!(ring.acquire(0), None);
        assert_eq!(ring.take_ready(), Some((b, 1)));
        ring.observe(c, Outcome::Failed);
        ring.release(c); // free
        assert_eq!(ring.acquire(0), Some(c));
        ring.observe(a, Outcome::Mapped);
        assert_eq!(ring.take_ready(), Some((a, 0)));
    }
}
