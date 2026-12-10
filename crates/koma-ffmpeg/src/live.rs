//! A count of live FFmpeg owners, kept only in tests: owners call [`opened`] when built and [`closed`] when
//! dropped, and each owner's test checks that the count returns to where it started (nothing leaks). In other
//! builds both functions do nothing.

#[cfg(test)]
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    /// Owners built minus owners dropped on this thread.
    static LIVE: Cell<isize> = const { Cell::new(0) };
}

/// Records that an owner was built.
#[cfg_attr(not(test), expect(dead_code, reason = "used by Task 7"))]
pub(crate) fn opened() {
    #[cfg(test)]
    LIVE.with(|live| live.set(live.get() + 1));
}

/// Records that an owner was dropped.
#[cfg_attr(not(test), expect(dead_code, reason = "used by Task 7"))]
pub(crate) fn closed() {
    #[cfg(test)]
    LIVE.with(|live| live.set(live.get() - 1));
}

/// Owners built minus owners dropped on this thread.
#[cfg(test)]
pub(crate) fn count() -> isize {
    LIVE.with(Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_are_counted() {
        let start = count();
        opened();
        opened();
        assert_eq!(count(), start + 2);
        closed();
        assert_eq!(count(), start + 1);
        closed();
        assert_eq!(count(), start);
    }
}
