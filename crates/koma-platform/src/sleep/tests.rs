use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{SleepError, SleepGuard, SleepInhibit};

struct FakeGuard {
    released: Arc<AtomicBool>,
}

impl SleepGuard for FakeGuard {
    fn release(&mut self) {
        self.released.store(true, Ordering::SeqCst);
    }
}

#[test]
fn validates_reason_strings() {
    for invalid in ["", "   ", "\t", "playing\nvideo", "playing\rvideo", "a\0b"] {
        assert_eq!(
            SleepInhibit::acquire(invalid).err(),
            Some(SleepError::InvalidReason),
            "{invalid:?}"
        );
    }
}

#[test]
fn releases_guard_on_drop_and_redacts_debug() {
    let released = Arc::new(AtomicBool::new(false));
    let guard = SleepInhibit::from_guard_result(Ok(Box::new(FakeGuard {
        released: Arc::clone(&released),
    })))
    .unwrap();
    assert_eq!(format!("{guard:?}"), "SleepInhibit { .. }");
    assert!(!released.load(Ordering::SeqCst));
    drop(guard);
    assert!(released.load(Ordering::SeqCst));

    assert_eq!(
        SleepInhibit::from_guard_result(Err(SleepError::Unsupported)).err(),
        Some(SleepError::Unsupported)
    );
}

#[test]
fn error_messages_are_static_and_redacted() {
    for (err, expected) in [
        (
            SleepError::InvalidReason,
            "sleep inhibition reason is empty or invalid",
        ),
        (
            SleepError::Unsupported,
            "operating system sleep inhibition is not supported on this platform yet",
        ),
        (
            SleepError::Unavailable,
            "operating system sleep inhibition is unavailable",
        ),
    ] {
        assert_eq!(err.to_string(), expected);
    }
}

#[cfg(not(target_os = "linux"))]
#[test]
fn acquire_returns_unsupported_on_windows_and_macos() {
    assert_eq!(
        SleepInhibit::acquire("Playing video").err(),
        Some(SleepError::Unsupported)
    );
}
