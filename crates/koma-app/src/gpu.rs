//! Logic-free GPU and Slint backend setup (coverage-excluded, docs/testing/coverage-exclusions.md).
// ADR-0019: `activate_wayland_surface` is the sole helper allowed to call `koma_platform`'s unsafe API.
#![deny(unsafe_code)]

use koma_app::lifecycle::no_gpu_message;
use koma_render::wgpu;
use slint::wgpu_30::WGPUConfiguration;

/// The shared `wgpu` device, kept so that shutdown can poll the GPU idle in stages 4 and 7, and its queue, to which only
/// the UI thread submits.
pub struct AppGpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// Opens the shared OS-native `wgpu` device and selects Slint's `winit` + `skia-wgpu` backend.
///
/// When not even a software GPU can be opened, presents the native error alert naming the missing
/// platform graphics API and linking to `docs/platforms.md`.
pub fn init() -> anyhow::Result<AppGpu> {
    let shared = match koma_render::open_device() {
        Ok(shared) => shared,
        Err(error) => {
            tracing::error!(%error, "no usable GPU");
            let (title, body) = no_gpu_message(std::env::consts::OS);
            let _ = koma_platform::show_error(title, &body);
            return Err(anyhow::anyhow!(body));
        }
    };
    let adapter_label = shared.adapter_label.as_str();
    let is_software = shared.is_software_adapter;
    tracing::info!(adapter_label, is_software, "GPU opened");
    let device = shared.device.clone();
    let queue = shared.queue.clone();
    let config = WGPUConfiguration::Manual {
        instance: shared.instance,
        adapter: shared.adapter,
        device: shared.device,
        queue: shared.queue,
    };
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("skia-wgpu".into())
        .require_wgpu_30(config)
        .select()
        .map_err(|error| anyhow::anyhow!("cannot initialize Slint backend: {error}"))?;
    #[cfg(target_os = "linux")]
    if let Err(error) = slint::set_xdg_app_id(koma_platform::SERVICE_ID) {
        tracing::warn!(%error, "could not set XDG application ID");
    }
    Ok(AppGpu { device, queue })
}

/// Calls `koma_platform::activate_wayland_surface` using live borrowed handles from winit (ADR-0019).
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub fn activate_wayland_surface(
    display: raw_window_handle::DisplayHandle<'_>,
    window: raw_window_handle::WindowHandle<'_>,
    token: &str,
) -> bool {
    // SAFETY: Caller passes borrowed handles obtained from a live winit window inside
    // `with_winit_window`, so any Wayland `wl_display` and `wl_surface` pointers stay valid
    // and associated for the duration of this call.
    unsafe { koma_platform::activate_wayland_surface(display.as_raw(), window.as_raw(), token) }
}
