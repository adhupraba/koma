//! Humble GPU setup for `koma-viewer`: opens the shared wgpu device via `koma-render`, creates the
//! optional FFmpeg hardware decode context, and hands the wgpu handles to Slint (`WGPUConfiguration::Manual`).
#![forbid(unsafe_code)]

use anyhow::{Context as _, Result};
use koma_ffmpeg::HardwareDevice;
use koma_render::HwDecodeCap;
use slint::wgpu_30::WGPUConfiguration;

/// The wgpu and hardware-decode handles shared between Slint, [`koma_render::Renderer`], and
/// [`koma_player::Player`].
pub struct GpuContext {
    /// The adapter name and backend for diagnostics.
    pub adapter_label: String,
    /// Human-readable hardware decode mode (`vulkan`, `vaapi`, or `software`).
    pub hw_decode_label: &'static str,
    /// Shared wgpu instance kept alive until after `Player` tears down.
    pub instance: wgpu::Instance,
    /// Shared wgpu device for off-UI-thread software staging and teardown polling.
    pub device: wgpu::Device,
    /// Shared wgpu queue kept alive until after `Player` tears down.
    pub queue: wgpu::Queue,
    /// Optional FFmpeg hardware decode context sharing this GPU.
    pub hardware: Option<HardwareDevice>,
    /// Configuration to pass to [`slint::BackendSelector::require_wgpu_30`].
    pub config: WGPUConfiguration,
}

/// Opens the shared OS-native GPU adapter, wgpu device and optional hardware decode context.
///
/// # Errors
/// Fails when no compatible GPU adapter is available or device creation fails.
pub fn init(no_hw: bool) -> Result<GpuContext> {
    let shared = koma_render::open_device().context("open shared GPU device")?;
    let (hardware, hw_decode_label) = if no_hw {
        (None, "software (--no-hw)")
    } else {
        match &shared.hw_decode {
            HwDecodeCap::Vulkan(vk) => match HardwareDevice::vulkan(vk) {
                Ok(dev) => (Some(dev), "vulkan"),
                Err(err) => {
                    tracing::warn!(%err, "Vulkan Video init failed, falling back to software");
                    (None, "software (vulkan fallback)")
                }
            },
            #[cfg(target_os = "linux")]
            HwDecodeCap::Vaapi(node) => match HardwareDevice::vaapi(node) {
                Ok(dev) => (Some(dev), "vaapi"),
                Err(err) => {
                    tracing::warn!(%err, "VA-API init failed, falling back to software");
                    (None, "software (vaapi fallback)")
                }
            },
            HwDecodeCap::None => (None, "software"),
        }
    };
    let instance = shared.instance.clone();
    let device = shared.device.clone();
    let queue = shared.queue.clone();
    Ok(GpuContext {
        adapter_label: shared.adapter_label,
        hw_decode_label,
        instance,
        device,
        queue,
        hardware,
        config: WGPUConfiguration::Manual {
            instance: shared.instance,
            adapter: shared.adapter,
            device: shared.device,
            queue: shared.queue,
        },
    })
}
