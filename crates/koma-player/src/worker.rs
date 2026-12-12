//! What the playback threads share: waking each other, and locks that a panic elsewhere does not spoil.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::thread::{self, Thread};

/// Wakes a worker thread that has nothing to do. The thread registers itself before it looks for work, so a wake-up that comes
/// earlier loses nothing.
#[derive(Clone, Default)]
pub(crate) struct Wake(Arc<OnceLock<Thread>>);

impl Wake {
    /// Makes the calling thread the one to wake.
    pub(crate) fn register(&self) {
        // A worker registers once, at its start.
        let _ = self.0.set(thread::current());
    }

    /// Wakes the thread, or lets its next park return at once.
    pub(crate) fn notify(&self) {
        if let Some(thread) = self.0.get() {
            thread.unpark();
        }
    }
}

/// Locks `mutex`. Koma's locks guard plain moves, so what they hold is whole also after a panic.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Like [`lock`], but `None` at once while another thread holds the lock.
pub(crate) fn try_lock<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::time::{Duration, Instant};

    use super::*;

    /// Whether something has woken this thread since its last park, or does within `wait`. A busy machine can only make a wake-up look
    /// late, so a test that expects one gives it long. Windows ends a wait up to a clock tick (16 ms) early, so the park takes longer than that.
    fn woken_within(wait: Duration) -> bool {
        let start = Instant::now();
        thread::park_timeout(wait + Duration::from_millis(30));
        start.elapsed() < wait
    }

    /// Whether something has woken this thread since its last park.
    pub(crate) fn was_woken() -> bool {
        woken_within(Duration::from_secs(1))
    }

    /// Whether nothing has woken this thread since its last park.
    pub(crate) fn was_left_alone() -> bool {
        !woken_within(Duration::from_millis(10))
    }

    /// A [`Wake`] for the calling thread.
    pub(crate) fn wakes_me() -> Wake {
        let wake = Wake::default();
        wake.register();
        wake
    }

    #[test]
    fn a_wake_reaches_the_registered_thread() {
        // Nobody to wake yet.
        Wake::default().notify();
        let wake = wakes_me();
        wake.clone().notify();
        assert!(was_woken());
        assert!(was_left_alone());
    }

    #[test]
    fn a_lock_survives_a_panic() {
        let mutex = Mutex::new(7);
        assert_eq!(try_lock(&mutex).map(|held| *held), Some(7));
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            let _held = mutex.lock().unwrap();
            panic!("a panic with the lock held");
        }));
        assert!(panicked.is_err() && mutex.is_poisoned());
        assert_eq!(*lock(&mutex), 7);
        assert_eq!(try_lock(&mutex).map(|held| *held), Some(7));
        let _held = lock(&mutex);
        assert!(try_lock(&mutex).is_none());
    }
}
