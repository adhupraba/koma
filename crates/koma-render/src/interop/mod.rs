//! Shared GPU device setup ([`open_device`]) and Linux zero-copy hardware surface import
//! (step 5 design, section 6.5; [ADR-0049](../../docs/adr/0049-unforgeable-hardware-tokens-in-core.md)).
//!
//! All adapter-selection, capability-probing, queue-filtering, and import-cache eviction policies live in
//! `crate::device_select` (100% pure and mutation-tested across all OSes). Real-GPU driver FFI calls are
//! isolated in the logic-free `linux_shim` submodule.

mod linux_shim;

use koma_core::hw::VulkanDevice;

use crate::frame::{GpuFrame, RenderError};
use crate::renderer::{ConvertWork, Output, Renderer};
use crate::uniforms::CONVERT_SIZE;

/// Hardware video-decoding capability available on the [`SharedGpu`] returned by [`open_device`].
#[derive(Clone, Debug)]
pub enum HwDecodeCap {
    /// No zero-copy hardware decode backend is available (software decode + staged upload).
    None,
    /// Shared Vulkan device token for zero-copy Vulkan Video decoding (`koma_ffmpeg::HardwareDevice::vulkan`).
    Vulkan(VulkanDevice),
    /// Linux DRM render node path (for example `/dev/dri/renderD129`) for zero-copy VA-API + DMA-BUF decoding.
    #[cfg(target_os = "linux")]
    Vaapi(std::path::PathBuf),
}

/// Shared `wgpu` instance, adapter, logical device, queue, and hardware-decode capability opened once per process.
#[derive(Debug)]
pub struct SharedGpu {
    /// The `wgpu` instance created for the OS-native backend.
    pub instance: wgpu::Instance,
    /// The selected GPU adapter (hardware preferred; `DeviceType::Cpu` fallback when none exists).
    pub adapter: wgpu::Adapter,
    /// The logical `wgpu` device shared with `koma-render`, `koma-player` staging, and Slint.
    pub device: wgpu::Device,
    /// The primary graphics queue paired with `device`.
    pub queue: wgpu::Queue,
    /// Human-readable adapter description (`"<name> (<backend>, <type>)"`) for diagnostics.
    pub adapter_label: String,
    /// `true` when `adapter` is a CPU/software fallback (`lavapipe` on Linux, `WARP` on Windows).
    pub is_software_adapter: bool,
    /// Hardware video-decoding capability bound to `device`.
    pub hw_decode: HwDecodeCap,
}

/// Opens Koma's shared GPU device on the OS-native backend (`Vulkan` on Linux/Unix, `Dx12` on Windows,
/// `Metal` on macOS).
///
/// Honours `WGPU_ADAPTER_NAME` (case-insensitive substring match), prefers hardware adapters in system
/// enumeration order (preserving `DRI_PRIME` and `VK_LAYER_MESA_device_select`), and falls back cleanly
/// to a `wgpu::DeviceType::Cpu` software adapter (`lavapipe` / `WARP`) when no hardware GPU is present.
///
/// # Errors
/// - [`RenderError::NoAdapter`] when no matching adapter exists on the OS-native backend.
/// - [`RenderError::DeviceOpen`] when creating the logical GPU device fails.
pub fn open_device() -> Result<SharedGpu, RenderError> {
    linux_shim::open_device()
}

pub(crate) use linux_shim::GpuImportCache;
#[cfg(test)]
pub(crate) use linux_shim::cache_stand_in;

#[allow(clippy::too_many_arguments)] // passes the draw's wgpu handles, convert uniforms and convert work to the shim
pub(crate) fn draw_gpu_surface(
    renderer: &mut Renderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    frame: &GpuFrame<'_>,
    target: &wgpu::Texture,
    output: Output<'_>,
    convert: &[u8; CONVERT_SIZE],
    work: ConvertWork,
    timestamps: Option<&wgpu::QuerySet>,
) -> Result<wgpu::SubmissionIndex, RenderError> {
    linux_shim::draw_gpu_surface(
        renderer, device, queue, frame, target, output, convert, work, timestamps,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use koma_core::hw::{
        CropRect, HwSurface, SemiPlanarFormat, SurfaceId, VulkanCommit, VulkanLockedFrame,
        VulkanSurface,
    };
    use koma_core::{ColourDescription, HdrMetadata, PixelFormat};

    use super::*;
    use crate::colour::Matrix;
    use crate::renderer::{Encoding, Glass, Scaler};
    use crate::testing::{
        OwnedFrame, OwnedSemiPlanarFrame, assert_image_near, linear_bt709_colour,
        make_rgba8_target, read_rgba8, reference, renderer, rgb_to_yuv_codes,
    };

    fn fake_lock_should_not_run(
        ctx: usize,
        f: &mut dyn FnMut(VulkanLockedFrame) -> Option<VulkanCommit>,
    ) {
        let counter = ctx as *const AtomicUsize;
        // SAFETY: `ctx` points to a stack `AtomicUsize` alive for the duration of the test call.
        unsafe { (*counter).fetch_add(1, Ordering::Relaxed) };
        let _ = f(VulkanLockedFrame {
            image: 0,
            vk_format: 0,
            layout: 0,
            semaphore: 0,
            wait_value: 0,
        });
    }

    #[test]
    fn open_device_succeeds_and_renders_semi_planar_frame() {
        let gpu = crate::testing::shared_gpu();
        assert!(!gpu.adapter_label.is_empty());

        let mut renderer = Renderer::new(&gpu.device);
        let colour = linear_bt709_colour(Matrix::Bt709, false);
        let mut planar = OwnedFrame::new(PixelFormat::Yuv420p, 16, 16, colour, 0);
        let cyan = rgb_to_yuv_codes([0.1, 0.75, 0.8], Matrix::Bt709, false, 8);
        for (p, code) in cyan.into_iter().enumerate() {
            planar.fill_plane(p, code);
        }
        let semi = OwnedSemiPlanarFrame::from_planar_with_padding(
            SemiPlanarFormat::Nv12,
            &planar,
            (16, 16),
            (0, 0),
            [0, 0, 0],
            0,
        );
        renderer
            .upload_semi_planar(&gpu.device, &gpu.queue, &semi.as_semi_planar())
            .expect("upload_semi_planar on open_device GPU failed");

        let output = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let target = make_rgba8_target(&gpu.device, 16, 16);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer
            .draw(&gpu.device, &mut encoder, &target, output)
            .expect("draw on open_device GPU failed");
        gpu.queue.submit([encoder.finish()]);

        let actual = read_rgba8(&gpu.device, &gpu.queue, &target);
        let expected = reference(&planar.as_source(), (16, 16), output);
        assert_image_near(&actual, &expected, "open_device semi-planar render");
    }

    fn make_dummy_gpu_frame(handle: u64, crop: CropRect, ctx: usize) -> GpuFrame<'static> {
        // SAFETY: test surface carries a non-matching dummy device handle (0xDEAD); `draw_gpu` must reject
        // it before invoking `fake_lock_should_not_run` or dereferencing any Vulkan handle.
        let surface = unsafe {
            VulkanSurface::new(
                SurfaceId { pool_id: 1, handle },
                0xDEAD,
                SemiPlanarFormat::Nv12,
                (16, 16),
                crop,
                ctx,
                fake_lock_should_not_run,
            )
        };
        GpuFrame {
            surface: HwSurface::Vulkan(surface),
            sample_aspect: (1, 1),
            colour: ColourDescription::default(),
            hdr: HdrMetadata::default(),
        }
    }

    #[test]
    fn refused_glass_keeps_the_uploaded_frame() {
        let (device, queue) = crate::testing::device();
        let mut renderer = renderer();
        let colour = linear_bt709_colour(Matrix::Bt709, false);
        let mut planar = OwnedFrame::new(PixelFormat::Yuv420p, 16, 16, colour, 0);
        let cyan = rgb_to_yuv_codes([0.1, 0.75, 0.8], Matrix::Bt709, false, 8);
        for (p, code) in cyan.into_iter().enumerate() {
            planar.fill_plane(p, code);
        }
        renderer.upload(device, queue, &planar.as_source()).unwrap();
        let lock_calls = AtomicUsize::new(0);
        let ctx = (&raw const lock_calls).addr();
        let frame = make_dummy_gpu_frame(1, CropRect::full(16, 16), ctx);
        let target = make_rgba8_target(device, 16, 16);
        let wrong_glass = make_rgba8_target(device, 4, 4);
        let output = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let refused = Output {
            glass: Some(Glass {
                target: &wrong_glass,
                sigma_px: 24.0,
            }),
            ..output
        };
        assert_eq!(
            renderer
                .draw_gpu(device, queue, &frame, &target, refused)
                .err(),
            Some(RenderError::GlassTarget)
        );
        assert_eq!(lock_calls.load(Ordering::Relaxed), 0);
        // A refused draw has no side effect: the uploaded frame is still the one drawn.
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer
            .draw(device, &mut encoder, &target, output)
            .unwrap();
        queue.submit([encoder.finish()]);
        assert_image_near(
            &read_rgba8(device, queue, &target),
            &reference(&planar.as_source(), (16, 16), output),
            "frame kept after a refused glass draw",
        );
    }

    #[test]
    fn draw_gpu_rejects_bad_target_crop_and_mismatched_device_without_locking() {
        let (device, queue) = crate::testing::device();
        let mut renderer = renderer();
        let output = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let lock_calls = AtomicUsize::new(0);
        let ctx = (&raw const lock_calls).addr();
        let subtitles = crate::SubtitleImage {
            pixels: &[255; 16],
            width: 2,
            height: 2,
            content: Some(crate::layout::Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            }),
        };
        let slot = crate::SubtitleStaging::new(device.clone())
            .write(&subtitles)
            .unwrap();
        renderer.set_subtitles_staged(device, slot);

        let bad_crop_frame = make_dummy_gpu_frame(1, CropRect::full(0, 16), ctx);
        let rgba8_target = make_rgba8_target(device, 16, 16);
        let glass_target = make_rgba8_target(device, 1, 1);
        let with_glass = Output {
            glass: Some(Glass {
                target: &glass_target,
                sigma_px: 24.0,
            }),
            ..output
        };
        assert_eq!(
            renderer
                .draw_gpu(device, queue, &bad_crop_frame, &rgba8_target, with_glass)
                .err(),
            Some(RenderError::GlassTarget)
        );
        assert_eq!(
            renderer
                .draw_gpu(device, queue, &bad_crop_frame, &rgba8_target, output)
                .err(),
            Some(RenderError::PlaneMismatch { plane: 0 })
        );

        let wrong_target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wrong format target"),
            size: wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        assert_eq!(
            renderer
                .draw_gpu(device, queue, &bad_crop_frame, &wrong_target, output)
                .err(),
            Some(RenderError::UnsupportedFormat)
        );

        let mismatch_frame = make_dummy_gpu_frame(2, CropRect::full(16, 16), ctx);
        assert_eq!(
            renderer
                .draw_gpu(device, queue, &mismatch_frame, &rgba8_target, output)
                .err(),
            Some(RenderError::HardwareImport)
        );

        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("draw_gpu_timed error test query set"),
            ty: wgpu::QueryType::Occlusion,
            count: crate::TIMESTAMP_COUNT,
        });
        assert_eq!(
            renderer
                .draw_gpu_timed(
                    device,
                    queue,
                    &mismatch_frame,
                    &rgba8_target,
                    output,
                    &query_set,
                )
                .err(),
            Some(RenderError::HardwareImport)
        );
        assert_eq!(
            lock_calls.load(Ordering::Relaxed),
            0,
            "rejected surfaces must never invoke lock_fn"
        );
        assert!(
            renderer.subtitles.has_pending() && renderer.subtitles.shown().is_some(),
            "a draw refused before its passes leaves the staged subtitles for the next one"
        );
    }

    #[test]
    fn draw_gpu_clears_active_frame_and_test_lock_callback_runs_directly() {
        let (device, queue) = crate::testing::device();
        let mut renderer = renderer();
        let output = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let lock_calls = AtomicUsize::new(0);
        let ctx = (&raw const lock_calls).addr();
        let rgba8_target = make_rgba8_target(device, 16, 16);

        let mut prior = OwnedFrame::new(
            PixelFormat::Yuv420p,
            16,
            16,
            linear_bt709_colour(Matrix::Bt709, true),
            0,
        );
        let white = rgb_to_yuv_codes([1.0, 1.0, 1.0], Matrix::Bt709, true, 8);
        for (p, code) in white.into_iter().enumerate() {
            prior.fill_plane(p, code);
        }
        renderer.upload(device, queue, &prior.as_source()).unwrap();

        let mismatch_frame = make_dummy_gpu_frame(2, CropRect::full(16, 16), ctx);
        assert_eq!(
            renderer
                .draw_gpu(device, queue, &mismatch_frame, &rgba8_target, output)
                .err(),
            Some(RenderError::HardwareImport)
        );
        let mut clear_enc =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer
            .draw(device, &mut clear_enc, &rgba8_target, output)
            .unwrap();
        queue.submit([clear_enc.finish()]);
        assert!(
            read_rgba8(device, queue, &rgba8_target)
                .iter()
                .all(|&px| px == [0, 0, 0, 255]),
            "draw after draw_gpu must clear to opaque black"
        );
        assert_eq!(lock_calls.load(Ordering::Relaxed), 0);

        // SAFETY: `ctx` points to live `lock_calls`; no Vulkan handle is dereferenced.
        let direct = unsafe {
            VulkanSurface::new(
                SurfaceId {
                    pool_id: 1,
                    handle: 3,
                },
                0xDEAD,
                SemiPlanarFormat::Nv12,
                (16, 16),
                CropRect::full(16, 16),
                ctx,
                fake_lock_should_not_run,
            )
        };
        assert_eq!(direct.with_locked(|locked| (locked.image, None)), 0);
        assert_eq!(lock_calls.load(Ordering::Relaxed), 1);

        // Verify `GpuFrame::from_surface` handles both `None` and `Some(HwSurface)`.
        assert!(
            GpuFrame::from_surface(
                None,
                (1, 1),
                ColourDescription::default(),
                HdrMetadata::default()
            )
            .is_none()
        );
        let wrapped = GpuFrame::from_surface(
            Some(HwSurface::Vulkan(direct)),
            (4, 3),
            ColourDescription::default(),
            HdrMetadata::default(),
        )
        .expect("Some surface must produce GpuFrame");
        assert_eq!(wrapped.sample_aspect, (4, 3));
        assert_eq!(wrapped.surface.id().handle, 3);
    }
}
