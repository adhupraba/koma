//! What can go wrong in the audio pipeline.

/// An error of the audio pipeline. Messages carry no user data (ADR-0028).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AudioError {
    /// A sample rate is zero or above [`MAX_RATE`](crate::resample::MAX_RATE).
    #[error("cannot convert {from} Hz to {to} Hz")]
    UnsupportedRate {
        /// The source's rate.
        from: u32,
        /// The device's rate.
        to: u32,
    },
}
