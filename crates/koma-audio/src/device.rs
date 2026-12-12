//! What Koma asks of the output device, and what its answers mean (ADR-0037).

use std::time::{Duration, Instant};

use cpal::ErrorKind;

use crate::layout::{HostKind, output_layout};
use crate::{DeviceFormat, OutputError, Renderer};

/// An output device as its sound system describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInfo {
    /// The sound system.
    pub host: HostKind,
    /// Frames per second.
    pub rate: u32,
    /// Samples in each frame.
    pub channels: u16,
}

/// The stream to open on a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamPlan {
    /// What the stream takes: the device's own rate and channel count.
    pub format: DeviceFormat,
    /// Frames for each callback, or the sound system's own choice.
    pub buffer: Option<u32>,
}

/// Hears why a stream stopped by itself.
pub type Ended = Box<dyn FnOnce(OutputError) + Send>;

/// A sound system: [`CpalBackend`](crate::CpalBackend), or a fake in tests. Its calls can wait for the sound server, so keep them off
/// the UI thread.
pub trait Backend: Send {
    /// Connects to the sound system anew and describes its default device.
    ///
    /// # Errors
    /// When no sound system answers or it has no device.
    fn device(&mut self) -> Result<DeviceInfo, OutputError>;

    /// Opens a stream on the device described last. It starts with [`Stream::play`]. `origin` is zero on the player's clock.
    ///
    /// Pause the [`Controls`](crate::Controls) before, and resume them once `play` has returned: the sound server asks for
    /// sound ahead of the start, and the audio clock would run before anything is heard.
    ///
    /// `ended` is told once when the stream stops by itself. Then describe the device and open again.
    ///
    /// # Errors
    /// When the device does not take the stream.
    fn open(
        &mut self,
        plan: &StreamPlan,
        renderer: Renderer,
        origin: Instant,
        ended: Ended,
    ) -> Result<Box<dyn Stream>, OutputError>;
}

/// An open stream. Dropping it closes it.
pub trait Stream: Send {
    /// Starts or resumes the device.
    ///
    /// # Errors
    /// When the device refuses.
    fn play(&self) -> Result<(), OutputError>;

    /// Suspends the device. Pause with [`Controls::set_paused`](crate::Controls::set_paused) first: that one fades.
    ///
    /// # Errors
    /// When the device refuses.
    fn suspend(&self) -> Result<(), OutputError>;
}

/// The stream that suits `device`.
///
/// On Linux it asks for 10 ms: `cpal` reported about 2 s of delay with the sound server's own choice (ADR-0037).
#[must_use]
pub fn plan(device: DeviceInfo) -> StreamPlan {
    StreamPlan {
        format: DeviceFormat {
            rate: device.rate,
            layout: output_layout(device.host, device.channels.into()),
        },
        buffer: match device.host {
            HostKind::PulseAudio | HostKind::Alsa => Some((device.rate / 100).max(1)),
            HostKind::Other => None,
        },
    }
}

/// When a buffer starts to sound, in nanoseconds of the player's clock. `now` is that clock's time in the callback, and
/// `delay` the time from the callback until the sound.
pub(crate) fn heard_at(now: Duration, delay: Duration) -> i64 {
    i64::try_from(now.saturating_add(delay).as_nanos()).unwrap_or(i64::MAX)
}

/// Why a device cannot be opened.
pub(crate) fn open_error(kind: ErrorKind) -> OutputError {
    match kind {
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => OutputError::NoDevice,
        ErrorKind::DeviceBusy => OutputError::Busy,
        ErrorKind::PermissionDenied => OutputError::Denied,
        _ => OutputError::Failed,
    }
}

/// Why a running stream ended; `None` when it plays on.
pub(crate) fn stream_error(kind: ErrorKind) -> Option<OutputError> {
    match kind {
        ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied | ErrorKind::Xrun => None,
        _ => Some(open_error(kind)),
    }
}

/// Tells `ended` the first reason why a stream ended. `cpal` can report several, from several threads.
pub(crate) fn first_end(ended: impl FnOnce(OutputError)) -> impl FnMut(ErrorKind) {
    let mut ended = Some(ended);
    move |kind| {
        if let Some((ended, error)) =
            stream_error(kind).and_then(|error| Some((ended.take()?, error)))
        {
            ended(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use koma_core::ChannelPosition::{
        BackLeft, BackRight, FrontCentre, FrontLeft, FrontRight, LowFrequency, Unknown,
    };

    use super::*;

    fn planned(host: HostKind, rate: u32, channels: u16) -> StreamPlan {
        plan(DeviceInfo {
            host,
            rate,
            channels,
        })
    }

    #[test]
    fn the_plan_keeps_the_devices_rate_and_channels() {
        let (l, r, c, lfe) = (FrontLeft, FrontRight, FrontCentre, LowFrequency);
        let pulse = planned(HostKind::PulseAudio, 48_000, 6);
        assert_eq!(pulse.format.rate, 48_000);
        assert_eq!(pulse.format.layout, [l, r, c, lfe, BackLeft, BackRight]);
        let alsa = planned(HostKind::Alsa, 44_100, 6);
        assert_eq!(alsa.format.rate, 44_100);
        assert_eq!(alsa.format.layout, [l, r, BackLeft, BackRight, c, lfe]);
        let other = planned(HostKind::Other, 96_000, 4);
        assert_eq!(other.format.layout, [l, r, Unknown, Unknown]);
    }

    #[test]
    fn linux_streams_ask_for_ten_milliseconds() {
        assert_eq!(planned(HostKind::PulseAudio, 48_000, 2).buffer, Some(480));
        assert_eq!(planned(HostKind::Alsa, 44_100, 2).buffer, Some(441));
        assert_eq!(planned(HostKind::PulseAudio, 1, 2).buffer, Some(1));
        assert_eq!(planned(HostKind::Other, 48_000, 2).buffer, None);
    }

    #[test]
    fn a_buffer_is_heard_after_the_devices_delay() {
        let ms = Duration::from_millis;
        assert_eq!(heard_at(ms(2_000), ms(15)), 2_015_000_000);
        assert_eq!(heard_at(Duration::MAX, ms(15)), i64::MAX);
    }

    #[test]
    fn errors_say_what_the_user_can_do() {
        for (kind, error) in [
            (ErrorKind::DeviceNotAvailable, OutputError::NoDevice),
            (ErrorKind::HostUnavailable, OutputError::NoDevice),
            (ErrorKind::DeviceBusy, OutputError::Busy),
            (ErrorKind::PermissionDenied, OutputError::Denied),
            (ErrorKind::UnsupportedConfig, OutputError::Failed),
            (ErrorKind::StreamInvalidated, OutputError::Failed),
        ] {
            assert_eq!(open_error(kind), error);
            assert_eq!(stream_error(kind), Some(error));
        }
    }

    #[test]
    fn the_end_of_a_stream_is_told_once() {
        let mut told = Vec::new();
        let mut report = first_end(|error| told.push(error));
        report(ErrorKind::Xrun);
        report(ErrorKind::DeviceNotAvailable);
        report(ErrorKind::BackendError);
        drop(report);
        assert_eq!(told, [OutputError::NoDevice]);
    }

    #[test]
    fn a_stream_outlives_a_new_route_and_glitches() {
        for kind in [
            ErrorKind::DeviceChanged,
            ErrorKind::RealtimeDenied,
            ErrorKind::Xrun,
        ] {
            assert_eq!(stream_error(kind), None);
        }
    }
}
