//! Logic-free GPU setup and Linux Vulkan/wgpu-hal zero-copy surface import shim.
//!
//! Every policy decision (adapter selection, Linux decode mode, DRM render-node matching, Vulkan queue
//! family selection, extension filtering, import-cache eviction, crop/device validation, and format mapping)
//! lives in `crate::device_select` and is 100% unit- and mutation-tested across Linux, Windows, and macOS.
//! This file holds only the OS-native GPU setup (`wgpu::Instance`/`Adapter`/`Device`) and Linux Vulkan
//! driver FFI calls (`wgpu-hal` `open_with_callback`, `VK_EXT_physical_device_drm`, `VkImage`/DMA-BUF
//! import, timeline semaphores, and image layout/queue-family barriers).

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};

use crate::device_select::{self, AdapterCandidate, ImportCache};
use crate::frame::{GpuFrame, RenderError};
use crate::interop::{HwDecodeCap, SharedGpu};
use crate::renderer::{ConvertWork, Output, Renderer};
use crate::uniforms::CONVERT_SIZE;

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
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

fn native_backend() -> wgpu::Backends {
    #[cfg(target_os = "windows")]
    {
        wgpu::Backends::DX12
    }
    #[cfg(target_os = "macos")]
    {
        wgpu::Backends::METAL
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        wgpu::Backends::VULKAN
    }
}

pub(crate) fn open_device() -> Result<SharedGpu, RenderError> {
    let backends = native_backend();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let mut adapters = block_on(instance.enumerate_adapters(backends));
    let candidates: Vec<AdapterCandidate> = adapters
        .iter()
        .map(|adapter| {
            let info = adapter.get_info();
            AdapterCandidate {
                name: info.name,
                device_type: info.device_type,
            }
        })
        .collect();
    let filter = std::env::var("WGPU_ADAPTER_NAME").ok();
    let index = device_select::pick_adapter_index(&candidates, filter.as_deref())
        .ok_or(RenderError::NoAdapter)?;
    let adapter = adapters.swap_remove(index);
    let info = adapter.get_info();
    let adapter_label = format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type);
    let is_software_adapter = info.device_type == wgpu::DeviceType::Cpu;
    let required_features = device_select::desired_wgpu_features(adapter.features());

    #[cfg(target_os = "linux")]
    if !is_software_adapter {
        return linux::open_vulkan_shared(
            instance,
            adapter,
            &info,
            adapter_label,
            required_features,
        );
    }

    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("koma shared device"),
        required_features,
        ..wgpu::DeviceDescriptor::default()
    }))
    .map_err(|_| RenderError::DeviceOpen)?;

    Ok(SharedGpu {
        instance,
        adapter,
        device,
        queue,
        adapter_label,
        is_software_adapter,
        hw_decode: HwDecodeCap::None,
    })
}

#[cfg(target_os = "linux")]
pub(crate) type GpuImportCache = ImportCache<linux::ImportedSurface>;

#[cfg(not(target_os = "linux"))]
pub(crate) type GpuImportCache = ImportCache<()>;

/// Puts an entry that no driver made into `cache`, for the tests of what a renderer lets go of.
#[cfg(test)]
pub(crate) fn cache_stand_in(
    cache: &mut GpuImportCache,
    device: &wgpu::Device,
    id: koma_core::hw::SurfaceId,
) {
    #[cfg(target_os = "linux")]
    cache.insert(id, linux::ImportedSurface::stand_in(device));
    #[cfg(not(target_os = "linux"))]
    {
        let _ = device;
        cache.insert(id, ());
    }
}

#[allow(clippy::too_many_arguments)] // passes the draw's wgpu handles, convert uniforms and convert work on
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
    #[cfg(target_os = "linux")]
    {
        linux::draw_gpu_surface(
            renderer, device, queue, frame, target, output, convert, work, timestamps,
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (
            renderer, device, queue, frame, target, output, convert, work, timestamps,
        );
        Err(RenderError::HardwareImport)
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CStr, CString, c_void};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::path::PathBuf;
    use std::ptr;

    use ash::vk::{self, Handle};
    use koma_core::hw::{
        DmaBufSurface, HwSurface, SemiPlanarFormat, SurfaceId, VulkanCommit, VulkanDevice,
        VulkanDeviceParts, VulkanSurface,
    };

    use crate::device_select::{
        self, LinuxDecodeChoice, LinuxDecodeProbes, QueueFamilyCandidate, RenderNodeEntry,
        WGPU_QUEUE_FAMILY,
    };
    use crate::frame::{GpuFrame, RenderError};
    use crate::interop::{HwDecodeCap, SharedGpu};
    use crate::renderer::{ConvertPipeline, ConvertWork, Output, Renderer};
    use crate::textures::{ActiveFrame, semi_planar_bind_group};
    use crate::uniforms::CONVERT_SIZE;

    const VK_STYPE_VIDEO_DECODE_VP9_FEATURES_KHR: i32 = 1_000_514_000;
    const VK_STYPE_VIDEO_MAINTENANCE_2_FEATURES_KHR: i32 = 1_000_586_000;
    const QUEUE_PRIORITY: [f32; 1] = [1.0];

    const EXT_VIDEO_QUEUE: &CStr = c"VK_KHR_video_queue";
    const EXT_VIDEO_DECODE_QUEUE: &CStr = c"VK_KHR_video_decode_queue";
    const EXT_VIDEO_DECODE_H264: &CStr = c"VK_KHR_video_decode_h264";
    const EXT_VIDEO_DECODE_H265: &CStr = c"VK_KHR_video_decode_h265";
    const EXT_VIDEO_DECODE_AV1: &CStr = c"VK_KHR_video_decode_av1";
    const EXT_VIDEO_DECODE_VP9: &CStr = c"VK_KHR_video_decode_vp9";
    const EXT_VIDEO_MAINTENANCE1: &CStr = c"VK_KHR_video_maintenance1";
    const EXT_VIDEO_MAINTENANCE2: &CStr = c"VK_KHR_video_maintenance2";
    const EXT_EXTERNAL_SEMAPHORE_FD: &CStr = c"VK_KHR_external_semaphore_fd";
    const EXT_IMAGE_FORMAT_LIST: &CStr = c"VK_KHR_image_format_list";
    const EXT_QUEUE_FAMILY_FOREIGN: &CStr = c"VK_EXT_queue_family_foreign";
    const EXT_PHYSICAL_DEVICE_DRM: &CStr = c"VK_EXT_physical_device_drm";

    const OPTIONAL_DEVICE_EXTENSIONS: &[&CStr] = &[
        EXT_VIDEO_QUEUE,
        EXT_VIDEO_DECODE_QUEUE,
        EXT_VIDEO_DECODE_H264,
        EXT_VIDEO_DECODE_H265,
        EXT_VIDEO_DECODE_AV1,
        EXT_VIDEO_DECODE_VP9,
        EXT_VIDEO_MAINTENANCE1,
        EXT_VIDEO_MAINTENANCE2,
        EXT_EXTERNAL_SEMAPHORE_FD,
        EXT_IMAGE_FORMAT_LIST,
        EXT_QUEUE_FAMILY_FOREIGN,
    ];

    #[repr(C)]
    struct RawBoolFeature {
        s_type: i32,
        p_next: *mut c_void,
        enabled: vk::Bool32,
    }

    pub(crate) enum ImportedSurface {
        Vulkan {
            _texture: wgpu::Texture,
            bind_group: wgpu::BindGroup,
        },
        DmaBuf {
            _y_texture: wgpu::Texture,
            _uv_texture: wgpu::Texture,
            y_image: vk::Image,
            uv_image: vk::Image,
            bind_group: wgpu::BindGroup,
        },
    }

    fn scan_drm_render_nodes() -> Vec<RenderNodeEntry> {
        let Ok(read_dir) = std::fs::read_dir("/dev/dri") else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        for entry in read_dir.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with("renderD") {
                continue;
            }
            let path = entry.path();
            let Ok(c_path) = CString::new(path.as_os_str().as_encoded_bytes()) else {
                continue;
            };
            // SAFETY: `libc::stat` is a C POD struct valid when zero-initialised before `libc::stat` fills it.
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            // SAFETY: `c_path` is a NUL-terminated path and `st` is valid writable storage.
            if unsafe { libc::stat(c_path.as_ptr(), &raw mut st) } == 0 {
                entries.push(RenderNodeEntry {
                    path,
                    major: libc::major(st.st_rdev),
                    minor: libc::minor(st.st_rdev),
                });
            }
        }
        entries
    }

    fn probe_render_node(
        raw_inst: &ash::Instance,
        phd: vk::PhysicalDevice,
        has_drm_ext: bool,
    ) -> Option<PathBuf> {
        if !has_drm_ext {
            return None;
        }
        let mut drm_props = vk::PhysicalDeviceDrmPropertiesEXT::default();
        let mut props2 = vk::PhysicalDeviceProperties2::default().push_next(&mut drm_props);
        // SAFETY: `raw_inst` and `phd` are live Vulkan handles; `props2` and `drm_props` are valid.
        unsafe { raw_inst.get_physical_device_properties2(phd, &mut props2) };
        if drm_props.has_render == vk::FALSE {
            return None;
        }
        let major = u32::try_from(drm_props.render_major).ok()?;
        let minor = u32::try_from(drm_props.render_minor).ok()?;
        let entries = scan_drm_render_nodes();
        device_select::match_render_node(&entries, major, minor)
    }

    fn query_queue_candidates(
        raw_inst: &ash::Instance,
        phd: vk::PhysicalDevice,
        has_video_queue: bool,
    ) -> Vec<QueueFamilyCandidate> {
        // SAFETY: `raw_inst` and `phd` are live Vulkan handles.
        let count = unsafe { raw_inst.get_physical_device_queue_family_properties2_len(phd) };
        let mut video_props = vec![vk::QueueFamilyVideoPropertiesKHR::default(); count];
        let mut props2: Vec<vk::QueueFamilyProperties2<'_>> = (0..count)
            .map(|_| vk::QueueFamilyProperties2::default())
            .collect();
        if has_video_queue {
            for (p2, vp) in props2.iter_mut().zip(video_props.iter_mut()) {
                p2.p_next = (&raw mut *vp).cast::<c_void>();
            }
        }
        // SAFETY: `props2` and `video_props` are properly sized and remain alive for the call.
        unsafe { raw_inst.get_physical_device_queue_family_properties2(phd, &mut props2) };
        props2
            .iter()
            .zip(video_props.iter())
            .enumerate()
            .map(|(idx, (p2, vp))| {
                let q = p2.queue_family_properties;
                QueueFamilyCandidate {
                    index: u32::try_from(idx).unwrap_or(u32::MAX),
                    count: q.queue_count,
                    flags: q.queue_flags.as_raw(),
                    video_ops: if has_video_queue {
                        vp.video_codec_operations.as_raw()
                    } else {
                        0
                    },
                }
            })
            .collect()
    }

    #[allow(clippy::struct_excessive_bools)] // mirrors distinct Vulkan physical-device feature flags
    struct ProbedFeatures {
        sampler_ycbcr: bool,
        host_query_reset: bool,
        sync2: bool,
        video_maint1: bool,
        video_maint2: bool,
        decode_vp9: bool,
    }

    fn probe_vulkan_features(
        raw_inst: &ash::Instance,
        phd: vk::PhysicalDevice,
        api_version: u32,
        has_maint1: bool,
        has_maint2: bool,
        has_decode_vp9: bool,
    ) -> ProbedFeatures {
        let has_vk12 = api_version >= vk::API_VERSION_1_2;
        let has_vk13 = api_version >= vk::API_VERSION_1_3;
        let mut ycbcr = vk::PhysicalDeviceSamplerYcbcrConversionFeatures::default();
        let mut hqr = vk::PhysicalDeviceHostQueryResetFeatures::default();
        let mut sync2 = vk::PhysicalDeviceSynchronization2Features::default();
        let mut maint1 = vk::PhysicalDeviceVideoMaintenance1FeaturesKHR::default();
        let mut maint2 = RawBoolFeature {
            s_type: VK_STYPE_VIDEO_MAINTENANCE_2_FEATURES_KHR,
            p_next: ptr::null_mut(),
            enabled: vk::FALSE,
        };
        let mut decode_vp9 = RawBoolFeature {
            s_type: VK_STYPE_VIDEO_DECODE_VP9_FEATURES_KHR,
            p_next: ptr::null_mut(),
            enabled: vk::FALSE,
        };

        let mut features2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut ycbcr);
        if has_vk12 {
            features2 = features2.push_next(&mut hqr);
        }
        if has_vk13 {
            features2 = features2.push_next(&mut sync2);
        }
        if has_maint1 {
            features2 = features2.push_next(&mut maint1);
        }
        if has_maint2 {
            maint2.p_next = features2.p_next;
            features2.p_next = (&raw mut maint2).cast::<c_void>();
        }
        if has_decode_vp9 {
            decode_vp9.p_next = features2.p_next;
            features2.p_next = (&raw mut decode_vp9).cast::<c_void>();
        }
        // SAFETY: `raw_inst` and `phd` are live Vulkan handles and all `pNext` structs live on the stack.
        unsafe { raw_inst.get_physical_device_features2(phd, &mut features2) };
        ProbedFeatures {
            sampler_ycbcr: ycbcr.sampler_ycbcr_conversion == vk::TRUE,
            host_query_reset: has_vk12 && hqr.host_query_reset == vk::TRUE,
            sync2: has_vk13 && sync2.synchronization2 == vk::TRUE,
            video_maint1: has_maint1 && maint1.video_maintenance1 == vk::TRUE,
            video_maint2: has_maint2 && maint2.enabled == vk::TRUE,
            decode_vp9: has_decode_vp9 && decode_vp9.enabled == vk::TRUE,
        }
    }

    #[allow(clippy::too_many_lines)] // Vulkan open_with_callback requires stack-owned pNext structs in one scope
    pub(super) fn open_vulkan_shared(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        info: &wgpu::AdapterInfo,
        adapter_label: String,
        required_features: wgpu::Features,
    ) -> Result<SharedGpu, RenderError> {
        let override_mode =
            device_select::parse_decode_override(std::env::var("KOMA_HW_DECODE").ok().as_deref());

        let (
            open_dev,
            choice,
            render_node,
            enabled_dev_exts,
            selected_queues,
            probed,
            inst_exts,
            get_proc_addr,
            raw_inst_handle,
            raw_phd_handle,
        ) = {
            // SAFETY: adapter was enumerated on `wgpu::Backends::VULKAN`.
            let hal_adapter = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }
                .ok_or(RenderError::DeviceOpen)?;
            let shared_inst = hal_adapter.shared_instance();
            let raw_inst = shared_inst.raw_instance();
            let phd = hal_adapter.raw_physical_device();

            // SAFETY: `raw_inst` and `phd` are live Vulkan handles.
            let ext_props = unsafe { raw_inst.enumerate_device_extension_properties(phd) }
                .map_err(|_| RenderError::DeviceOpen)?;
            let avail_exts: Vec<&CStr> = ext_props
                .iter()
                .filter_map(|p| p.extension_name_as_c_str().ok())
                .collect();
            let has_ext = |name: &CStr| avail_exts.contains(&name);

            // SAFETY: `raw_inst` and `phd` are live Vulkan handles.
            let api_version = unsafe { raw_inst.get_physical_device_properties(phd) }.api_version;
            let has_video_queue = has_ext(EXT_VIDEO_QUEUE) && has_ext(EXT_VIDEO_DECODE_QUEUE);
            let queue_candidates = query_queue_candidates(raw_inst, phd, has_video_queue);
            let selected_queues =
                device_select::select_vulkan_queues(WGPU_QUEUE_FAMILY, &queue_candidates);
            // FFmpeg's decode, compute and transfer work must not share wgpu's queue family, because both
            // libraries submit to the same `VkQueue` without a common mutex.
            let (has_separate_decode_queue, has_separate_compute_queue) =
                device_select::separate_queue_support(WGPU_QUEUE_FAMILY, &selected_queues);
            let render_node = probe_render_node(raw_inst, phd, has_ext(EXT_PHYSICAL_DEVICE_DRM));
            let probed = probe_vulkan_features(
                raw_inst,
                phd,
                api_version,
                has_ext(EXT_VIDEO_MAINTENANCE1),
                has_ext(EXT_VIDEO_MAINTENANCE2),
                has_ext(EXT_VIDEO_DECODE_VP9),
            );

            let has_vulkan_decode_queue = has_video_queue
                && probed.sampler_ycbcr
                && probed.host_query_reset
                && probed.sync2
                && has_separate_decode_queue;
            let has_dmabuf_import =
                required_features.contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF);

            let choice = device_select::choose_linux_decode_mode(
                LinuxDecodeProbes {
                    vendor: info.vendor,
                    is_cpu: false,
                    has_vulkan_decode_queue,
                    has_separate_compute_queue,
                    has_dmabuf_import,
                    has_render_node: render_node.is_some(),
                },
                override_mode,
            );

            // Stack-owned feature structs chained onto `DeviceCreateInfo.p_next` during `open_with_callback`.
            let mut feat_ycbcr = vk::PhysicalDeviceSamplerYcbcrConversionFeatures::default()
                .sampler_ycbcr_conversion(probed.sampler_ycbcr);
            let mut feat_hqr = vk::PhysicalDeviceHostQueryResetFeatures::default()
                .host_query_reset(probed.host_query_reset);
            let mut feat_sync2 = vk::PhysicalDeviceSynchronization2Features::default()
                .synchronization2(probed.sync2);
            let mut feat_maint1 = vk::PhysicalDeviceVideoMaintenance1FeaturesKHR::default()
                .video_maintenance1(probed.video_maint1);
            let mut feat_maint2 = RawBoolFeature {
                s_type: VK_STYPE_VIDEO_MAINTENANCE_2_FEATURES_KHR,
                p_next: ptr::null_mut(),
                enabled: vk::Bool32::from(probed.video_maint2),
            };
            let mut feat_decode_vp9 = RawBoolFeature {
                s_type: VK_STYPE_VIDEO_DECODE_VP9_FEATURES_KHR,
                p_next: ptr::null_mut(),
                enabled: vk::Bool32::from(probed.decode_vp9),
            };

            let mut enabled_dev_exts: Vec<&'static CStr> = Vec::new();
            let extra_queues = selected_queues.clone();
            let open_dev = {
                let callback: Box<wgpu::hal::vulkan::CreateDeviceCallback<'_>> = Box::new(|args| {
                    let extras = device_select::filter_optional_extensions(
                        &avail_exts,
                        OPTIONAL_DEVICE_EXTENSIONS,
                        args.extensions,
                    );
                    args.extensions.extend(extras);
                    enabled_dev_exts.clone_from(args.extensions);

                    for index in
                        device_select::extra_queue_families(WGPU_QUEUE_FAMILY, &extra_queues)
                    {
                        args.queue_create_infos.push(
                            vk::DeviceQueueCreateInfo::default()
                                .queue_family_index(index)
                                .queue_priorities(&QUEUE_PRIORITY),
                        );
                    }

                    if probed.sampler_ycbcr {
                        *args.create_info = args.create_info.push_next(&mut feat_ycbcr);
                    }
                    if probed.host_query_reset {
                        *args.create_info = args.create_info.push_next(&mut feat_hqr);
                    }
                    if probed.sync2 {
                        *args.create_info = args.create_info.push_next(&mut feat_sync2);
                    }
                    if probed.video_maint1 {
                        *args.create_info = args.create_info.push_next(&mut feat_maint1);
                    }
                    if probed.video_maint2 {
                        feat_maint2.p_next = args.create_info.p_next.cast_mut();
                        args.create_info.p_next = (&raw mut feat_maint2).cast::<c_void>();
                    }
                    if probed.decode_vp9 {
                        feat_decode_vp9.p_next = args.create_info.p_next.cast_mut();
                        args.create_info.p_next = (&raw mut feat_decode_vp9).cast::<c_void>();
                    }
                });
                // SAFETY: callback only enables extensions/features verified above on this physical device.
                unsafe {
                    hal_adapter.open_with_callback(
                        required_features,
                        &wgpu::Limits::default(),
                        &wgpu::MemoryHints::default(),
                        Some(callback),
                    )
                }
                .map_err(|_| RenderError::DeviceOpen)?
            };

            let inst_exts = shared_inst.extensions().to_vec();
            let get_proc_addr = shared_inst.entry().static_fn().get_instance_proc_addr as usize;
            let raw_inst_handle = raw_inst.handle().as_raw();
            let raw_phd_handle = phd.as_raw();
            (
                open_dev,
                choice,
                render_node,
                enabled_dev_exts,
                selected_queues,
                probed,
                inst_exts,
                get_proc_addr,
                raw_inst_handle,
                raw_phd_handle,
            )
        };

        let raw_dev_handle = open_dev.device.raw_device().handle().as_raw();
        let desc = wgpu::DeviceDescriptor {
            label: Some("koma shared vulkan device"),
            required_features,
            ..wgpu::DeviceDescriptor::default()
        };
        // SAFETY: `open_dev` was created directly from `adapter` with `required_features`.
        let (device, queue) = unsafe { adapter.create_device_from_hal(open_dev, &desc) }
            .map_err(|_| RenderError::DeviceOpen)?;

        let hw_decode = match choice {
            LinuxDecodeChoice::Vulkan => {
                // SAFETY: all Vulkan handles, extension lists, queue families, and feature flags come directly
                // from the live `wgpu::Instance`/`Device` returned inside `SharedGpu`.
                let token = unsafe {
                    VulkanDevice::new(VulkanDeviceParts {
                        get_proc_addr,
                        instance: raw_inst_handle,
                        physical_device: raw_phd_handle,
                        device: raw_dev_handle,
                        instance_extensions: inst_exts,
                        device_extensions: enabled_dev_exts,
                        queues: selected_queues,
                        has_video_maintenance1: probed.video_maint1,
                        has_video_maintenance2: probed.video_maint2,
                        has_vp9_decode: probed.decode_vp9,
                    })
                };
                HwDecodeCap::Vulkan(token)
            }
            LinuxDecodeChoice::Vaapi => render_node.map_or(HwDecodeCap::None, HwDecodeCap::Vaapi),
            LinuxDecodeChoice::None => HwDecodeCap::None,
        };

        Ok(SharedGpu {
            instance,
            adapter,
            device,
            queue,
            adapter_label,
            is_software_adapter: false,
            hw_decode,
        })
    }

    fn record_vulkan_barriers(
        device: &wgpu::Device,
        label: &str,
        src_stage: vk::PipelineStageFlags,
        dst_stage: vk::PipelineStageFlags,
        barriers: &[vk::ImageMemoryBarrier<'_>],
    ) -> Result<wgpu::CommandBuffer, RenderError> {
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
        let ok = {
            // SAFETY: `device` is a live Vulkan device; raw device handle is used only to record barriers.
            let hal_dev = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }
                .ok_or(RenderError::HardwareImport)?;
            let raw_dev = hal_dev.raw_device();
            // SAFETY: `encoder` is freshly created and used exclusively in Raw mode for this barrier CB.
            unsafe {
                encoder.as_hal_mut::<wgpu::hal::api::Vulkan, _, _>(|hal_enc| {
                    let Some(hal_enc) = hal_enc else {
                        return false;
                    };
                    let cmd = hal_enc.raw_handle();
                    raw_dev.cmd_pipeline_barrier(
                        cmd,
                        src_stage,
                        dst_stage,
                        vk::DependencyFlags::empty(),
                        &[],
                        &[],
                        barriers,
                    );
                    true
                })
            }
        };
        if !ok {
            return Err(RenderError::HardwareImport);
        }
        Ok(encoder.finish())
    }

    #[allow(clippy::too_many_arguments)] // passes the draw's wgpu handles, convert uniforms and convert work on
    pub(super) fn draw_gpu_surface(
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
        let passes = GpuPasses {
            output,
            convert,
            work,
            timestamps,
        };
        match &frame.surface {
            HwSurface::Vulkan(vk_surface) => {
                draw_vulkan_surface(renderer, device, queue, frame, vk_surface, target, passes)
            }
            HwSurface::DmaBuf(dmabuf) => {
                draw_dmabuf_surface(renderer, device, queue, frame, dmabuf, target, passes)
            }
        }
    }

    /// What the passes of one hardware draw need besides the wgpu handles.
    #[derive(Clone, Copy)]
    struct GpuPasses<'a> {
        output: Output<'a>,
        convert: &'a [u8; CONVERT_SIZE],
        work: ConvertWork,
        timestamps: Option<&'a wgpu::QuerySet>,
    }

    fn encode_gpu_render_passes(
        renderer: &mut Renderer,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        surface_id: SurfaceId,
        frame: ActiveFrame,
        target: &wgpu::Texture,
        passes: GpuPasses<'_>,
    ) {
        renderer.stage_convert(encoder, 0, passes.convert);
        #[allow(clippy::expect_used)]
        // invariant: caller populated gpu_cache before encoding passes
        let bind_group = renderer
            .gpu_cache
            .get(surface_id)
            .expect("invariant: imported surface cached")
            .bind_group()
            .clone();
        let converted_generation = renderer.run_convert(
            encoder,
            ConvertPipeline::SemiPlanar,
            &bind_group,
            passes.work,
            passes.timestamps,
        );
        renderer.scale_and_output(
            device,
            encoder,
            target,
            passes.output,
            frame,
            converted_generation,
            passes.timestamps,
        );
    }

    #[allow(clippy::too_many_lines)] // keeps Vulkan lock scope single and explicit
    fn draw_vulkan_surface(
        renderer: &mut Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &GpuFrame<'_>,
        surface: &VulkanSurface<'_>,
        target: &wgpu::Texture,
        passes: GpuPasses<'_>,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        if !device_select::has_required_surface_features(device.features(), false, surface.format())
        {
            return Err(RenderError::HardwareImport);
        }
        let actual_device = {
            // SAFETY: read-only inspection of the active Vulkan device handle.
            let hal_dev = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }
                .ok_or(RenderError::HardwareImport)?;
            hal_dev.raw_device().handle().as_raw()
        };
        device_select::vulkan_surface_matches_device(surface.device(), actual_device)?;

        let crop = surface.crop();
        let coded = surface.coded_size();
        let fmt = surface.format();
        let id = surface.id();

        surface.with_locked(|locked| {
            let Some(signal_value) = device_select::vulkan_signal_value(locked.wait_value) else {
                return (Err(RenderError::HardwareImport), None);
            };
            let raw_image = vk::Image::from_raw(locked.image);
            let raw_sem = vk::Semaphore::from_raw(locked.semaphore);

            if renderer.gpu_cache.get(id).is_none() {
                let wgpu_format = device_select::vulkan_multiplanar_format(fmt);
                let size = wgpu::Extent3d {
                    width: coded.0,
                    height: coded.1,
                    depth_or_array_layers: 1,
                };
                let hal_desc = wgpu::hal::TextureDescriptor {
                    label: Some("koma vulkan video image"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu_format,
                    usage: wgpu::wgt::TextureUses::RESOURCE,
                    memory_flags: wgpu::hal::MemoryFlags::empty(),
                    view_formats: Vec::new(),
                };
                let hal_tex = {
                    // SAFETY: `device` is a live Vulkan `wgpu::Device`.
                    let Some(hal_dev) = (unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() })
                    else {
                        return (Err(RenderError::HardwareImport), None);
                    };
                    // SAFETY: `raw_image` belongs to `device`. `wgpu-hal` needs it valid until the drop callback
                    // runs, that is until this texture is dropped. FFmpeg's frame pool keeps it alive while the
                    // pool lives; the import cache drops a pool's textures when the next pool's first frame
                    // arrives, so before the old pool is freed the caller must call `Renderer::forget_film`, drop
                    // the `Renderer` or draw the next pool. `koma-viewer` drops its renderer before the `Player`.
                    // Both `Some(drop_callback)` (prevents `vkDestroyImage`) and `TextureMemory::External`
                    // (prevents `vkFreeMemory`) are required by `wgpu-hal` so FFmpeg retains ownership.
                    unsafe {
                        hal_dev.texture_from_raw(
                            raw_image,
                            &hal_desc,
                            Some(Box::new(|| {})),
                            wgpu::hal::vulkan::TextureMemory::External,
                        )
                    }
                };
                let wgpu_desc = wgpu::TextureDescriptor {
                    label: Some("koma vulkan video texture"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu_format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                };
                // SAFETY: `hal_tex` matches `wgpu_desc` and will be transitioned to `SHADER_READ_ONLY_OPTIMAL`
                // in `acquire_cb` before `render_cb` samples it.
                let texture = unsafe {
                    device.create_texture_from_hal::<wgpu::hal::api::Vulkan>(
                        hal_tex,
                        &wgpu_desc,
                        wgpu::wgt::TextureUses::RESOURCE,
                    )
                };
                let y_view = texture.create_view(&wgpu::TextureViewDescriptor {
                    aspect: wgpu::TextureAspect::Plane0,
                    ..wgpu::TextureViewDescriptor::default()
                });
                let uv_view = texture.create_view(&wgpu::TextureViewDescriptor {
                    aspect: wgpu::TextureAspect::Plane1,
                    ..wgpu::TextureViewDescriptor::default()
                });
                let bind_group = semi_planar_bind_group(
                    device,
                    &renderer.convert_semi_layout,
                    &renderer.convert_uniforms,
                    &y_view,
                    &uv_view,
                );
                renderer.gpu_cache.insert(
                    id,
                    ImportedSurface::Vulkan {
                        _texture: texture,
                        bind_group,
                    },
                );
            }

            let barrier = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::SHADER_READ)
                .old_layout(vk::ImageLayout::from_raw(locked.layout))
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(raw_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });
            let acquire_cb = match record_vulkan_barriers(
                device,
                "koma vulkan acquire",
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                &[barrier],
            ) {
                Ok(cb) => cb,
                Err(err) => return (Err(err), None),
            };

            let mut render_encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("koma gpu draw"),
                });
            encode_gpu_render_passes(
                renderer,
                device,
                &mut render_encoder,
                id,
                ActiveFrame {
                    width: crop.width,
                    height: crop.height,
                    sample_aspect: frame.sample_aspect,
                },
                target,
                passes,
            );
            let render_cb = render_encoder.finish();

            {
                // SAFETY: `raw_sem` is a live Vulkan timeline semaphore on this `VkDevice`.
                let Some(hal_queue) = (unsafe { queue.as_hal::<wgpu::hal::api::Vulkan>() }) else {
                    return (Err(RenderError::HardwareImport), None);
                };
                hal_queue.add_wait_semaphore(
                    raw_sem,
                    Some(locked.wait_value),
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                );
                hal_queue.add_signal_semaphore(raw_sem, Some(signal_value));
            }
            let submission = queue.submit([acquire_cb, render_cb]);
            let commit = VulkanCommit {
                new_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL.as_raw(),
                new_access: vk::AccessFlags2::SHADER_READ.as_raw(),
                signal_value,
            };
            (Ok(submission), Some(commit))
        })
    }

    fn import_dmabuf_plane(
        device: &wgpu::Device,
        label: &'static str,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
        layer: koma_core::hw::DmaBufLayer<'_>,
    ) -> Result<(wgpu::Texture, vk::Image), RenderError> {
        // SAFETY: `layer.fd` is a valid borrowed Unix file descriptor for the duration of this call.
        let dup_fd = unsafe { libc::dup(layer.fd.as_raw_fd()) };
        if dup_fd < 0 {
            return Err(RenderError::HardwareImport);
        }
        // SAFETY: `dup_fd` is a freshly duplicated non-negative file descriptor owned exclusively here.
        let owned_fd = unsafe { OwnedFd::from_raw_fd(dup_fd) };
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let hal_desc = wgpu::hal::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::wgt::TextureUses::RESOURCE,
            memory_flags: wgpu::hal::MemoryFlags::empty(),
            view_formats: Vec::new(),
        };
        let (hal_tex, raw_image) = {
            // SAFETY: `device` is a live Vulkan `wgpu::Device`.
            let hal_dev = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }
                .ok_or(RenderError::HardwareImport)?;
            // SAFETY: `owned_fd`, `modifier`, `pitch`, and `offset` describe this valid DMA-BUF plane.
            let hal_tex = unsafe {
                hal_dev.texture_from_dmabuf_fd(
                    owned_fd,
                    &hal_desc,
                    layer.modifier,
                    u64::from(layer.pitch),
                    layer.offset,
                )
            }
            .map_err(|_| RenderError::HardwareImport)?;
            // SAFETY: handle is read for queue-family barriers and never destroyed manually.
            let raw_image = unsafe { hal_tex.raw_handle() };
            (hal_tex, raw_image)
        };
        let wgpu_desc = wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        // SAFETY: `hal_tex` matches `wgpu_desc` and will be acquired into `SHADER_READ_ONLY_OPTIMAL`.
        let texture = unsafe {
            device.create_texture_from_hal::<wgpu::hal::api::Vulkan>(
                hal_tex,
                &wgpu_desc,
                wgpu::wgt::TextureUses::RESOURCE,
            )
        };
        Ok((texture, raw_image))
    }

    #[allow(clippy::too_many_lines)] // single atomic acquire + render + release submit
    fn draw_dmabuf_surface(
        renderer: &mut Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &GpuFrame<'_>,
        dmabuf: &DmaBufSurface<'_>,
        target: &wgpu::Texture,
        passes: GpuPasses<'_>,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        if !device_select::has_required_surface_features(device.features(), true, dmabuf.format) {
            return Err(RenderError::HardwareImport);
        }
        let (gfx_family, foreign_family) = {
            // SAFETY: read-only inspection of Vulkan queue family index and enabled device extensions.
            let hal_dev = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }
                .ok_or(RenderError::HardwareImport)?;
            let foreign = if hal_dev
                .enabled_device_extensions()
                .contains(&EXT_QUEUE_FAMILY_FOREIGN)
            {
                vk::QUEUE_FAMILY_FOREIGN_EXT
            } else {
                vk::QUEUE_FAMILY_EXTERNAL
            };
            (hal_dev.queue_family_index(), foreign)
        };

        let id = dmabuf.id;
        if renderer.gpu_cache.get(id).is_none() {
            let (y_fmt, uv_fmt) = device_select::dmabuf_plane_formats(dmabuf.format);
            let (cw, ch) =
                SemiPlanarFormat::chroma_dimensions(dmabuf.coded_size.0, dmabuf.coded_size.1);
            let (y_texture, y_image) = import_dmabuf_plane(
                device,
                "koma dmabuf plane y",
                dmabuf.coded_size.0,
                dmabuf.coded_size.1,
                y_fmt,
                dmabuf.layers[0],
            )?;
            let (uv_texture, uv_image) = import_dmabuf_plane(
                device,
                "koma dmabuf plane uv",
                cw,
                ch,
                uv_fmt,
                dmabuf.layers[1],
            )?;
            let y_view = y_texture.create_view(&wgpu::TextureViewDescriptor::default());
            let uv_view = uv_texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = semi_planar_bind_group(
                device,
                &renderer.convert_semi_layout,
                &renderer.convert_uniforms,
                &y_view,
                &uv_view,
            );
            renderer.gpu_cache.insert(
                id,
                ImportedSurface::DmaBuf {
                    _y_texture: y_texture,
                    _uv_texture: uv_texture,
                    y_image,
                    uv_image,
                    bind_group,
                },
            );
        }

        let (y_image, uv_image) = match renderer.gpu_cache.get(id) {
            Some(ImportedSurface::DmaBuf {
                y_image, uv_image, ..
            }) => (*y_image, *uv_image),
            _ => return Err(RenderError::HardwareImport),
        };

        let subresource = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };
        let make_barrier = |image, old_layout, new_layout, src_q, dst_q, src_a, dst_a| {
            vk::ImageMemoryBarrier::default()
                .src_access_mask(src_a)
                .dst_access_mask(dst_a)
                .old_layout(old_layout)
                .new_layout(new_layout)
                .src_queue_family_index(src_q)
                .dst_queue_family_index(dst_q)
                .image(image)
                .subresource_range(subresource)
        };
        let acquire_barriers = [
            make_barrier(
                y_image,
                vk::ImageLayout::GENERAL,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                foreign_family,
                gfx_family,
                vk::AccessFlags::empty(),
                vk::AccessFlags::SHADER_READ,
            ),
            make_barrier(
                uv_image,
                vk::ImageLayout::GENERAL,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                foreign_family,
                gfx_family,
                vk::AccessFlags::empty(),
                vk::AccessFlags::SHADER_READ,
            ),
        ];
        let acquire_cb = record_vulkan_barriers(
            device,
            "koma dmabuf acquire",
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            &acquire_barriers,
        )?;

        let mut render_encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("koma dmabuf draw"),
        });
        let crop = dmabuf.crop;
        encode_gpu_render_passes(
            renderer,
            device,
            &mut render_encoder,
            id,
            ActiveFrame {
                width: crop.width,
                height: crop.height,
                sample_aspect: frame.sample_aspect,
            },
            target,
            passes,
        );
        let render_cb = render_encoder.finish();

        let release_barriers = [
            make_barrier(
                y_image,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::ImageLayout::GENERAL,
                gfx_family,
                foreign_family,
                vk::AccessFlags::SHADER_READ,
                vk::AccessFlags::empty(),
            ),
            make_barrier(
                uv_image,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::ImageLayout::GENERAL,
                gfx_family,
                foreign_family,
                vk::AccessFlags::SHADER_READ,
                vk::AccessFlags::empty(),
            ),
        ];
        let release_cb = record_vulkan_barriers(
            device,
            "koma dmabuf release",
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            &release_barriers,
        )?;

        Ok(queue.submit([acquire_cb, render_cb, release_cb]))
    }

    impl ImportedSurface {
        /// A surface of no driver: an ordinary texture and a bind group with nothing in it.
        #[cfg(test)]
        pub(crate) fn stand_in(device: &wgpu::Device) -> Self {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("koma stand-in surface"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("koma stand-in surface"),
                entries: &[],
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("koma stand-in surface"),
                layout: &layout,
                entries: &[],
            });
            Self::Vulkan {
                _texture: texture,
                bind_group,
            }
        }

        pub(crate) fn bind_group(&self) -> &wgpu::BindGroup {
            match self {
                Self::Vulkan { bind_group, .. } | Self::DmaBuf { bind_group, .. } => bind_group,
            }
        }
    }
}
