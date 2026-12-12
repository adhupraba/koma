//! The sound device through `cpal`. Passes values on; the decisions are in `device.rs` (coverage exclusion). Only the choice
//! between the sound server and ALSA is here, because it is the attempt to connect.

use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Host, StreamConfig};

use crate::device::{DeviceInfo, StreamPlan, first_end, heard_at, open_error};
use crate::layout::HostKind;
use crate::{OutputError, Renderer};

/// The system's sound output. Its calls can wait for the sound server, so keep them off the UI thread.
pub struct CpalOutput {
    kind: HostKind,
    host: Host,
}

impl CpalOutput {
    /// Connects to the sound system: on Linux the sound server, or ALSA without one.
    ///
    /// # Errors
    /// When no sound system answers.
    pub fn new() -> Result<Self, OutputError> {
        let (kind, host) = connect()?;
        Ok(Self { kind, host })
    }

    /// Describes the default device.
    ///
    /// # Errors
    /// When there is no device, or it does not answer.
    pub fn device(&self) -> Result<DeviceInfo, OutputError> {
        let device = self.host.default_output_device();
        let config = device
            .ok_or(OutputError::NoDevice)?
            .default_output_config()
            .map_err(|error| open_error(error.kind()))?;
        Ok(DeviceInfo {
            host: self.kind,
            rate: config.sample_rate(),
            channels: config.channels(),
        })
    }

    /// Opens a stream on the default device, to be started with [`OutputStream::play`]. `origin` is zero on the player's clock.
    ///
    /// Pause the [`Controls`](crate::Controls) before, and resume them once `play` has returned: the sound server asks for
    /// sound ahead of the start, and the audio clock would run before anything is heard.
    ///
    /// `ended` is told once when the stream stops by itself. Then make a new `CpalOutput` and open again: the old one may
    /// belong to a sound server that is gone.
    ///
    /// # Errors
    /// When the device does not take the stream.
    pub fn open(
        &self,
        plan: &StreamPlan,
        mut renderer: Renderer,
        origin: Instant,
        ended: impl FnOnce(OutputError) + Send + 'static,
    ) -> Result<OutputStream, OutputError> {
        let config = StreamConfig {
            channels: u16::try_from(plan.format.layout.len()).unwrap_or(u16::MAX),
            sample_rate: plan.format.rate,
            buffer_size: plan.buffer.map_or(BufferSize::Default, BufferSize::Fixed),
        };
        let mut ended = first_end(ended);
        self.host
            .default_output_device()
            .ok_or(OutputError::NoDevice)?
            .build_output_stream(
                config,
                move |out: &mut [f32], info| {
                    let time = info.timestamp();
                    let delay = time.playback.duration_since(time.callback);
                    renderer.render(out, heard_at(origin.elapsed(), delay));
                },
                move |error| ended(error.kind()),
                None,
            )
            .map(OutputStream)
            .map_err(|error| open_error(error.kind()))
    }
}

/// An open stream. Dropping it closes it.
pub struct OutputStream(cpal::Stream);

impl OutputStream {
    /// Starts or resumes the device.
    ///
    /// # Errors
    /// When the device refuses.
    pub fn play(&self) -> Result<(), OutputError> {
        self.0.play().map_err(|error| open_error(error.kind()))
    }

    /// Suspends the device. Pause with [`Controls::set_paused`](crate::Controls::set_paused) first: that one fades.
    ///
    /// # Errors
    /// When the device refuses.
    pub fn suspend(&self) -> Result<(), OutputError> {
        self.0.pause().map_err(|error| open_error(error.kind()))
    }
}

#[cfg(target_os = "linux")]
fn connect() -> Result<(HostKind, Host), OutputError> {
    use cpal::{HostId, host_from_id};
    host_from_id(HostId::PulseAudio)
        .map(|host| (HostKind::PulseAudio, host))
        .or_else(|_| host_from_id(HostId::Alsa).map(|host| (HostKind::Alsa, host)))
        .map_err(|error| open_error(error.kind()))
}

#[cfg(not(target_os = "linux"))]
// The Linux version can fail.
#[allow(clippy::unnecessary_wraps)]
fn connect() -> Result<(HostKind, Host), OutputError> {
    Ok((HostKind::Other, cpal::default_host()))
}
