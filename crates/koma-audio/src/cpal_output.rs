//! The sound device through `cpal`. Passes values on; the decisions are in `device.rs` (coverage exclusion). Only the choice
//! between the sound server and ALSA is here, because it is the attempt to connect.

use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Host, StreamConfig};

use crate::device::{
    Backend, DeviceInfo, Ended, Stream, StreamPlan, first_end, heard_at, open_error,
};
use crate::layout::HostKind;
use crate::{OutputError, Renderer};

/// The system's sound output: on Linux the sound server, or ALSA without one.
#[derive(Default)]
pub struct CpalBackend {
    /// Made anew for each device, because a restart of the sound server leaves the old one without any.
    host: Option<Host>,
}

impl Backend for CpalBackend {
    fn device(&mut self) -> Result<DeviceInfo, OutputError> {
        let (kind, host) = connect()?;
        let device = self.host.insert(host).default_output_device();
        let config = device
            .ok_or(OutputError::NoDevice)?
            .default_output_config()
            .map_err(|error| open_error(error.kind()))?;
        Ok(DeviceInfo {
            host: kind,
            rate: config.sample_rate(),
            channels: config.channels(),
        })
    }

    fn open(
        &mut self,
        plan: &StreamPlan,
        mut renderer: Renderer,
        origin: Instant,
        ended: Ended,
    ) -> Result<Box<dyn Stream>, OutputError> {
        let config = StreamConfig {
            channels: u16::try_from(plan.format.layout.len()).unwrap_or(u16::MAX),
            sample_rate: plan.format.rate,
            buffer_size: plan.buffer.map_or(BufferSize::Default, BufferSize::Fixed),
        };
        let mut ended = first_end(ended);
        let device = self.host.as_ref().and_then(Host::default_output_device);
        let stream = device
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
            .map_err(|error| open_error(error.kind()))?;
        Ok(Box::new(stream))
    }
}

impl Stream for cpal::Stream {
    fn play(&self) -> Result<(), OutputError> {
        StreamTrait::play(self).map_err(|error| open_error(error.kind()))
    }

    fn suspend(&self) -> Result<(), OutputError> {
        self.pause().map_err(|error| open_error(error.kind()))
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
