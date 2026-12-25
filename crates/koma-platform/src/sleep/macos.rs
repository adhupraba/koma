//! macOS sleep-inhibition stub until native `IOPMAssertionCreateWithName` support is tested (ADR-0061).

use super::{SleepError, SleepGuard};

pub(crate) fn acquire(_reason: &str) -> Result<Box<dyn SleepGuard>, SleepError> {
    Err(SleepError::Unsupported)
}
