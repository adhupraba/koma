//! What can go wrong in the audio pipeline.

/// An error of the audio pipeline. Messages carry no user data (ADR-0028).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AudioError {
    /// A sample rate is outside [`RATES`](crate::resample::RATES).
    #[error("cannot convert {from} Hz to {to} Hz")]
    UnsupportedRate {
        /// The source's rate.
        from: u32,
        /// The device's rate.
        to: u32,
    },
}

/// Why no sound reaches a device. Messages carry no user data (ADR-0028).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OutputError {
    /// There is no output device, or it went away.
    #[error("no audio output device is available")]
    NoDevice,
    /// Another program holds the device.
    #[error("the audio output device is in use")]
    Busy,
    /// The system does not let Koma use the device.
    #[error("access to the audio output device was denied")]
    Denied,
    /// Anything else.
    #[error("the audio output failed")]
    Failed,
}
