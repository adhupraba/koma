//! Humble GPU setup for `koma-viewer`: creates a wgpu device and hands it to Slint (`WGPUConfiguration::Manual`).
#![forbid(unsafe_code)]

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};

use anyhow::{Context as _, Result, anyhow};
use slint::wgpu_30::WGPUConfiguration;

struct ThreadWaker(Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => thread::park(),
        }
    }
}

/// The wgpu handles shared between Slint and [`koma_render::Renderer`].
pub struct GpuContext {
    /// The adapter name and backend for diagnostics.
    pub adapter_label: String,
    /// Configuration to pass to [`slint::BackendSelector::require_wgpu_30`].
    pub config: WGPUConfiguration,
}

/// Opens the default primary-backend GPU adapter and device for Slint and `koma-render`.
///
/// # Errors
/// Fails when no primary-backend GPU adapter is available or device creation fails.
pub fn init() -> Result<GpuContext> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapters = block_on(instance.enumerate_adapters(wgpu::Backends::PRIMARY));
    let adapter = adapters
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("no primary-backend GPU adapter available"))?;
    let info = adapter.get_info();
    let adapter_label = format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type);
    let required_features = adapter.features() & wgpu::Features::TIMESTAMP_QUERY;
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("koma-viewer device"),
        required_features,
        required_limits: wgpu::Limits::default(),
        ..wgpu::DeviceDescriptor::default()
    }))
    .context("create wgpu device")?;
    Ok(GpuContext {
        adapter_label,
        config: WGPUConfiguration::Manual {
            instance,
            adapter,
            device,
            queue,
        },
    })
}
