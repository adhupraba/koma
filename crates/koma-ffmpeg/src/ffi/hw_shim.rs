//! Logic-free FFI shim for Linux Vulkan Video and VA-API hardware decoding.
//!
//! Every policy decision (codec/format eligibility, crop validation, DRM layer mapping, Vulkan usage/flag
//! filtering, fallback predicates, and pool-id tracking) lives in `crate::hw` and is 100% unit- and
//! mutation-tested on all three CI operating systems. This file holds only the thin parameter-passing calls
//! into FFmpeg's hardware-device, `get_format`, and `DRM_PRIME` / `AVVkFrame` APIs, which require a real
//! hardware GPU driver to execute.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ffmpeg_sys_next as sys;
use koma_core::hw::{HwSurface, VulkanDevice};

use crate::FfmpegError;
use crate::ffi::decode::Decoder;
use crate::ffi::frame::{Frame, VideoFrame};
use crate::guard::non_null;
use crate::hw::{self, HwKind, PoolTracker};
use crate::live;

/// Shared, reference-counted FFmpeg hardware device context (`AVHWDeviceContext`) suitable for opening one
/// or more [`VideoDecoder`](crate::VideoDecoder) instances.
///
/// Cloning increments FFmpeg's atomic `AVBufferRef` reference count; dropping decrements it. A
/// `HardwareDevice` is safe to send and share across threads.
pub struct HardwareDevice {
    device_ref: NonNull<sys::AVBufferRef>,
    kind: HwKind,
}

// SAFETY: `AVBufferRef` uses atomic reference counting (`libavutil/buffer.c`, FFmpeg 9.1), and FFmpeg's
// `AVHWDeviceContext` (Vulkan with per-queue locking / VA-API with thread-safe `VADisplay`) is designed to
// be referenced concurrently by decoders and hardware frame pools across threads.
unsafe impl Send for HardwareDevice {}
// SAFETY: same as `Send`; `&HardwareDevice` only clones the `AVBufferRef` (`av_buffer_ref`) or reads `kind`.
unsafe impl Sync for HardwareDevice {}

impl Clone for HardwareDevice {
    fn clone(&self) -> Self {
        // SAFETY: `self.device_ref` is a live `AVBufferRef`; `av_buffer_ref` atomically increments its
        // refcount and allocates a new reference wrapper.
        #[allow(clippy::expect_used)]
        // invariant: cloning an existing AVBufferRef fails only on fatal process OOM
        let cloned = non_null(unsafe { sys::av_buffer_ref(self.device_ref.as_ptr()) })
            .expect("invariant: av_buffer_ref failed on live HardwareDevice");
        live::opened();
        Self {
            device_ref: cloned,
            kind: self.kind,
        }
    }
}

impl Drop for HardwareDevice {
    fn drop(&mut self) {
        let mut ptr = self.device_ref.as_ptr();
        // SAFETY: `self.device_ref` came from `av_hwdevice_ctx_alloc`/`create` or `av_buffer_ref` and is
        // owned by this `HardwareDevice`.
        unsafe { sys::av_buffer_unref(&raw mut ptr) };
        live::closed();
    }
}

impl HardwareDevice {
    /// Wraps `koma-render`'s shared Vulkan device in an FFmpeg `AV_HWDEVICE_TYPE_VULKAN` device context.
    ///
    /// FFmpeg borrows the supplied `VkInstance`, `VkPhysicalDevice` and `VkDevice` without taking ownership
    /// of them; the caller must keep `koma-render`'s device alive until every `HardwareDevice`,
    /// `VideoDecoder` and decoded hardware `VideoFrame` derived from it has been dropped.
    ///
    /// # Errors
    /// [`FfmpegError::UnsupportedCodec`] on platforms where FFmpeg was built without Vulkan Video;
    /// [`FfmpegError::OutOfMemory`] or an FFmpeg error if device-context initialisation fails.
    pub fn vulkan(device: &VulkanDevice) -> Result<Self, FfmpegError> {
        #[cfg(target_os = "linux")]
        {
            linux::open_vulkan(device)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = device;
            Err(FfmpegError::UnsupportedCodec)
        }
    }

    /// Opens an FFmpeg `AV_HWDEVICE_TYPE_VAAPI` device context on the given Linux DRM render node (for
    /// example `/dev/dri/renderD129`).
    ///
    /// # Errors
    /// [`FfmpegError::Ffmpeg`] with `AVERROR(EINVAL)` if `render_node` contains an interior NUL byte, or
    /// FFmpeg's error if opening the DRM/VA-API device fails.
    #[cfg(target_os = "linux")]
    pub fn vaapi(render_node: &std::path::Path) -> Result<Self, FfmpegError> {
        linux::open_vaapi(render_node)
    }

    /// Which hardware backend this device wraps.
    pub(crate) fn kind(&self) -> HwKind {
        self.kind
    }

    /// Raw `AVBufferRef` pointer for `av_buffer_ref` when configuring a decoder.
    pub(crate) fn as_ptr(&self) -> *const sys::AVBufferRef {
        self.device_ref.as_ptr()
    }
}

/// Per-decoder state pointed to by `AVCodecContext.opaque` while hardware decoding is configured.
pub(crate) struct HwCallbackState {
    // Read by the Linux `get_format_callback`; kept unconditionally so `install_hw_context` stays cross-OS.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    kind: HwKind,
    hw_active: AtomicBool,
    format_seq: AtomicU64,
}

impl HwCallbackState {
    /// Whether the most recent `get_format` negotiation kept hardware decoding active.
    pub(crate) fn is_active(&self) -> bool {
        self.hw_active.load(Ordering::Acquire)
    }

    /// Sequence counter bumped each time `get_format` selects a hardware pixel format.
    pub(crate) fn format_seq(&self) -> u64 {
        self.format_seq.load(Ordering::Acquire)
    }
}

/// Returns the backend kind for an optional hardware device.
pub(crate) fn device_kind(hardware: Option<&HardwareDevice>) -> Option<HwKind> {
    hardware.map(HardwareDevice::kind)
}

/// Returns whether `decoder`'s optional hardware callback state still reports hardware decoding active.
pub(crate) fn is_decoder_hw_active(decoder: &Decoder) -> bool {
    decoder
        .hw_state
        .as_deref()
        .is_none_or(HwCallbackState::is_active)
}

/// Clears any prior hardware mapping and pool id on `frame` before the decoder refills it.
pub(crate) fn clear_frame_hw(frame: &mut VideoFrame) {
    frame.pool_id = 0;
    clear_drm_map(&mut frame.drm_map);
}

/// Resolves `frame`'s hardware pool id and prepares any VA-API `DRM_PRIME` mapping after `receive_frame`.
pub(crate) fn attach_frame_hw(
    decoder: &Decoder,
    pool_tracker: &mut PoolTracker,
    frame: &mut VideoFrame,
) {
    // SAFETY: `decoder.context` is a live `AVCodecContext`.
    let avctx_frames_ptr = unsafe { avctx_hw_frames_ctx_ptr(decoder.context.as_ptr()) };
    let format_seq = decoder
        .hw_state
        .as_deref()
        .map_or(0, HwCallbackState::format_seq);
    let frame_frames_ptr = frame_hw_frames_ctx_ptr(&frame.frame);
    frame.pool_id = pool_tracker.resolve(avctx_frames_ptr, format_seq, frame_frames_ptr);
    sync_and_map_hw_frame(&frame.frame, &mut frame.drm_map);
}

impl VideoFrame {
    /// Marks this frame as carrying a fake hardware surface, for tests in dependent crates.
    #[cfg(feature = "fakes")]
    pub fn set_fake_hw_surface(&mut self) {
        self.fake_hw = true;
    }

    /// Borrows this picture's hardware surface for zero-copy GPU import when it was produced by a hardware
    /// decoder; returns `None` for software pictures and empty frames.
    #[must_use]
    pub fn hw_surface(&self) -> Option<HwSurface<'_>> {
        #[cfg(feature = "fakes")]
        if self.fake_hw {
            return Some(fake_hw_surface());
        }
        extract_hw_surface(&self.frame, self.drm_map.as_ref(), self.pool_id)
    }
}

#[cfg(feature = "fakes")]
fn fake_hw_surface<'a>() -> HwSurface<'a> {
    use koma_core::hw::{
        CropRect, SemiPlanarFormat, SurfaceId, VulkanCommit, VulkanLockedFrame, VulkanSurface,
    };

    fn fake_lock(
        _context: usize,
        callback: &mut dyn FnMut(VulkanLockedFrame) -> Option<VulkanCommit>,
    ) {
        let _ = callback(VulkanLockedFrame {
            image: 0,
            vk_format: 0,
            layout: 0,
            semaphore: 0,
            wait_value: 0,
        });
    }

    // SAFETY: test-only surface with dummy driver handles; consumers inspect its metadata only.
    let surface = unsafe {
        VulkanSurface::new(
            SurfaceId {
                pool_id: 1,
                handle: 1,
            },
            0,
            SemiPlanarFormat::Nv12,
            (16, 16),
            CropRect::full(16, 16),
            0,
            fake_lock,
        )
    };
    HwSurface::Vulkan(surface)
}

/// Attaches `hardware`, `extra_hw_frames` and the `get_format` callback to an unopened `AVCodecContext`
/// when `hardware` is `Some`.
///
/// # Safety
/// `context` must be a freshly allocated, unopened `AVCodecContext` whose `opaque` and `get_format` fields
/// are unused. Any returned `Box<HwCallbackState>` must remain alive at its heap address until after
/// `avcodec_free_context` has completed for `context`.
pub(crate) unsafe fn maybe_install_hw_context(
    context: *mut sys::AVCodecContext,
    hardware: Option<&HardwareDevice>,
    extra_hw_frames: u32,
) -> Result<Option<Box<HwCallbackState>>, FfmpegError> {
    match hardware {
        // SAFETY: caller's contract.
        Some(hw) => unsafe { install_hw_context(context, hw, extra_hw_frames) }.map(Some),
        None => Ok(None),
    }
}

/// Attaches `hardware`, `extra_hw_frames` and the `get_format` callback to an unopened `AVCodecContext`.
///
/// # Safety
/// `context` must be a freshly allocated, unopened `AVCodecContext` whose `opaque` and `get_format` fields
/// are unused. The returned `Box<HwCallbackState>` must remain alive at its heap address until after
/// `avcodec_free_context` has completed for `context`.
pub(crate) unsafe fn install_hw_context(
    context: *mut sys::AVCodecContext,
    hardware: &HardwareDevice,
    extra_hw_frames: u32,
) -> Result<Box<HwCallbackState>, FfmpegError> {
    // SAFETY: `hardware.as_ptr()` is a live `AVBufferRef`.
    let dev_ref = non_null(unsafe { sys::av_buffer_ref(hardware.as_ptr()) })?;
    let state = Box::new(HwCallbackState {
        kind: hardware.kind(),
        hw_active: AtomicBool::new(true),
        format_seq: AtomicU64::new(0),
    });
    let state_ptr: *const HwCallbackState = &raw const *state;
    // SAFETY: caller guarantees `context` is valid and unopened; `avcodec_free_context` unrefs `hw_device_ctx`.
    unsafe {
        (*context).hw_device_ctx = dev_ref.as_ptr();
        (*context).extra_hw_frames = hw::extra_hw_frames_cint(extra_hw_frames);
        (*context).opaque = state_ptr.cast_mut().cast();
        #[cfg(target_os = "linux")]
        {
            (*context).get_format = Some(linux::get_format_callback);
        }
    }
    Ok(state)
}

/// Returns the raw address of `(*avctx).hw_frames_ctx->data`, or `0` when no hardware frame pool is bound.
///
/// # Safety
/// `context` must be a valid `AVCodecContext`.
pub(crate) unsafe fn avctx_hw_frames_ctx_ptr(context: *const sys::AVCodecContext) -> usize {
    // SAFETY: caller guarantees `context` is readable; `hw_frames_ctx` is either null or a live `AVBufferRef`.
    unsafe {
        let frames_ref = (*context).hw_frames_ctx;
        if frames_ref.is_null() {
            0
        } else {
            (*frames_ref).data.addr()
        }
    }
}

/// Returns the raw address of `frame.hw_frames_ctx->data`, or `0` for software frames.
pub(crate) fn frame_hw_frames_ctx_ptr(frame: &Frame) -> usize {
    let frames_ref = frame.raw().hw_frames_ctx;
    if frames_ref.is_null() {
        0
    } else {
        // SAFETY: `frames_ref` is a live `AVBufferRef` owned by `frame`.
        unsafe { (*frames_ref).data.addr() }
    }
}

/// Releases any mapped `DRM_PRIME` frame buffers before `VideoFrame` is refilled.
pub(crate) fn clear_drm_map(drm_map: &mut Option<Frame>) {
    if let Some(mapped) = drm_map.as_mut() {
        // SAFETY: `mapped` owns a live `AVFrame`; `av_frame_unref` releases its mapped DRM fds/buffers.
        unsafe { sys::av_frame_unref(mapped.as_mut_ptr()) };
    }
}

/// Synchronises a newly received VA-API frame and maps it to a reusable `DRM_PRIME` frame on Linux.
///
/// No-op for software frames, Vulkan Video frames, and non-Linux hosts.
pub(crate) fn sync_and_map_hw_frame(frame: &Frame, drm_map: &mut Option<Frame>) {
    #[cfg(target_os = "linux")]
    linux::sync_and_map_vaapi(frame, drm_map);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (frame, drm_map);
    }
}

/// Borrows the hardware surface of `frame` as a [`HwSurface`], or `None` for software or unsupported frames.
pub(crate) fn extract_hw_surface<'a>(
    frame: &'a Frame,
    drm_map: Option<&'a Frame>,
    pool_id: u64,
) -> Option<HwSurface<'a>> {
    #[cfg(target_os = "linux")]
    {
        linux::extract_hw_surface(frame, drm_map, pool_id)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (frame, drm_map, pool_id);
        None
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::os::fd::BorrowedFd;
    use std::path::Path;
    use std::ptr::{self, NonNull};
    use std::sync::atomic::Ordering;

    use ffmpeg_sys_next as sys;
    use koma_core::hw::{
        DmaBufLayer, DmaBufSurface, HwSurface, SurfaceId, VulkanCommit, VulkanDevice,
        VulkanLockedFrame, VulkanSurface,
    };

    use super::{HardwareDevice, HwCallbackState};
    use crate::FfmpegError;
    use crate::error::check;
    use crate::ffi::frame::Frame;
    use crate::guard::{guarded, non_null};
    use crate::hw::{self, HwKind, RawDrmLayer, RawDrmObject, RawDrmPlane};
    use crate::live;

    const VK_STYPE_FEATURES_2: i32 = 1_000_059_000;
    const VK_STYPE_VULKAN_1_1_FEATURES: i32 = 49;
    const VK_STYPE_VULKAN_1_2_FEATURES: i32 = 51;
    const VK_STYPE_VULKAN_1_3_FEATURES: i32 = 53;
    const VK_STYPE_VIDEO_DECODE_VP9_FEATURES_KHR: i32 = 1_000_514_000;
    const VK_STYPE_VIDEO_MAINTENANCE_1_FEATURES_KHR: i32 = 1_000_515_000;
    const VK_STYPE_VIDEO_MAINTENANCE_2_FEATURES_KHR: i32 = 1_000_586_000;

    #[repr(C)]
    struct VkFeatures11 {
        s_type: i32,
        p_next: *mut c_void,
        flags: [u32; 12],
    }

    #[repr(C)]
    struct VkFeatures12 {
        s_type: i32,
        p_next: *mut c_void,
        flags: [u32; 47],
    }

    #[repr(C)]
    struct VkFeatures13 {
        s_type: i32,
        p_next: *mut c_void,
        flags: [u32; 15],
    }

    #[repr(C)]
    struct VkVideoBoolFeature {
        s_type: i32,
        p_next: *mut c_void,
        enabled: u32,
    }

    /// Heap-owned backing storage referenced by `AVVulkanDeviceContext` pointers, freed by
    /// `AVHWDeviceContext.free` when the last FFmpeg reference to the device context drops.
    struct VulkanDeviceStorage {
        /// Backing buffer for `AVVulkanDeviceContext::enabled_inst_extensions`.
        _inst_exts: Box<[*const c_char]>,
        /// Backing buffer for `AVVulkanDeviceContext::enabled_dev_extensions`.
        _dev_exts: Box<[*const c_char]>,
        vk11: VkFeatures11,
        vk12: VkFeatures12,
        vk13: VkFeatures13,
        vm1: VkVideoBoolFeature,
        vm2: VkVideoBoolFeature,
        vp9: VkVideoBoolFeature,
    }

    /// Casts a pointer stored by FFmpeg in a `uint8_t *` field (`AVBufferRef::data` or `AVFrame::data[0]`)
    /// to its aligned C struct type. FFmpeg allocates these structs via `av_mallocz` (≥32-byte aligned).
    #[allow(clippy::cast_ptr_alignment)]
    fn cast_aligned<T>(ptr: *mut u8) -> *mut T {
        ptr.cast::<T>()
    }

    unsafe extern "C" fn free_vulkan_device_storage(ctx: *mut sys::AVHWDeviceContext) {
        guarded((), || {
            if ctx.is_null() {
                return;
            }
            // SAFETY: `ctx->user_opaque` was set from `Box::into_raw` in `open_vulkan` and is freed once here.
            let opaque = unsafe { (*ctx).user_opaque };
            if !opaque.is_null() {
                // SAFETY: matches `Box::into_raw` of `Box<VulkanDeviceStorage>`.
                let _ = unsafe { Box::from_raw(opaque.cast::<VulkanDeviceStorage>()) };
                live::closed();
            }
        });
    }

    #[derive(Clone, Copy)]
    struct VulkanExtLists {
        inst_ptr: *const *const c_char,
        inst_len: c_int,
        dev_ptr: *const *const c_char,
        dev_len: c_int,
    }

    fn build_vulkan_storage(device: &VulkanDevice) -> (*mut VulkanDeviceStorage, VulkanExtLists) {
        let inst_exts: Box<[*const c_char]> = device
            .instance_extensions()
            .iter()
            .map(|ext| ext.as_ptr())
            .collect();
        let inst_ptr = if inst_exts.is_empty() {
            ptr::null()
        } else {
            inst_exts.as_ptr()
        };
        let inst_len = c_int::try_from(inst_exts.len()).unwrap_or(c_int::MAX);
        let dev_exts: Box<[*const c_char]> = device
            .device_extensions()
            .iter()
            .map(|ext| ext.as_ptr())
            .collect();
        let dev_ptr = if dev_exts.is_empty() {
            ptr::null()
        } else {
            dev_exts.as_ptr()
        };
        let dev_len = c_int::try_from(dev_exts.len()).unwrap_or(c_int::MAX);

        let mut vk11_flags = [0_u32; 12];
        vk11_flags[10] = 1; // samplerYcbcrConversion
        let mut vk12_flags = [0_u32; 47];
        vk12_flags[36] = 1; // hostQueryReset
        vk12_flags[37] = 1; // timelineSemaphore
        let mut vk13_flags = [0_u32; 15];
        vk13_flags[9] = 1; // synchronization2

        let storage = Box::new(VulkanDeviceStorage {
            _inst_exts: inst_exts,
            _dev_exts: dev_exts,
            vk11: VkFeatures11 {
                s_type: VK_STYPE_VULKAN_1_1_FEATURES,
                p_next: ptr::null_mut(),
                flags: vk11_flags,
            },
            vk12: VkFeatures12 {
                s_type: VK_STYPE_VULKAN_1_2_FEATURES,
                p_next: ptr::null_mut(),
                flags: vk12_flags,
            },
            vk13: VkFeatures13 {
                s_type: VK_STYPE_VULKAN_1_3_FEATURES,
                p_next: ptr::null_mut(),
                flags: vk13_flags,
            },
            vm1: VkVideoBoolFeature {
                s_type: VK_STYPE_VIDEO_MAINTENANCE_1_FEATURES_KHR,
                p_next: ptr::null_mut(),
                enabled: u32::from(device.has_video_maintenance1()),
            },
            vm2: VkVideoBoolFeature {
                s_type: VK_STYPE_VIDEO_MAINTENANCE_2_FEATURES_KHR,
                p_next: ptr::null_mut(),
                enabled: u32::from(device.has_video_maintenance2()),
            },
            vp9: VkVideoBoolFeature {
                s_type: VK_STYPE_VIDEO_DECODE_VP9_FEATURES_KHR,
                p_next: ptr::null_mut(),
                enabled: u32::from(device.has_vp9_decode()),
            },
        });
        live::opened();
        (
            Box::into_raw(storage),
            VulkanExtLists {
                inst_ptr,
                inst_len,
                dev_ptr,
                dev_len,
            },
        )
    }

    /// Populates `AVHWDeviceContext` and its `AVVulkanDeviceContext` from `device` and links `storage_ptr`.
    unsafe fn populate_vulkan_device_ctx(
        dev_ref: *mut sys::AVBufferRef,
        device: &VulkanDevice,
        storage_ptr: *mut VulkanDeviceStorage,
        exts: VulkanExtLists,
    ) {
        // SAFETY: `storage_ptr` stays pinned until `free_vulkan_device_storage` drops it; `dev_ref` holds an
        // uninitialised `AVHWDeviceContext`.
        unsafe {
            let mut next: *mut c_void = ptr::null_mut();
            if device.has_vp9_decode() {
                (*storage_ptr).vp9.p_next = next;
                next = (&raw mut (*storage_ptr).vp9).cast();
            }
            if device.has_video_maintenance2() {
                (*storage_ptr).vm2.p_next = next;
                next = (&raw mut (*storage_ptr).vm2).cast();
            }
            if device.has_video_maintenance1() {
                (*storage_ptr).vm1.p_next = next;
                next = (&raw mut (*storage_ptr).vm1).cast();
            }
            (*storage_ptr).vk13.p_next = next;
            (*storage_ptr).vk12.p_next = (&raw mut (*storage_ptr).vk13).cast();
            (*storage_ptr).vk11.p_next = (&raw mut (*storage_ptr).vk12).cast();

            let dev_ctx: *mut sys::AVHWDeviceContext = cast_aligned((*dev_ref).data);
            (*dev_ctx).user_opaque = storage_ptr.cast();
            (*dev_ctx).free = Some(free_vulkan_device_storage);

            let vk_ctx = (*dev_ctx).hwctx.cast::<sys::AVVulkanDeviceContext>();
            let proc_addr: sys::PFN_vkGetInstanceProcAddr =
                std::mem::transmute(device.get_proc_addr());
            (*vk_ctx).get_proc_addr = proc_addr;
            (*vk_ctx).inst =
                ptr::with_exposed_provenance_mut(usize::try_from(device.instance()).unwrap_or(0));
            (*vk_ctx).phys_dev = ptr::with_exposed_provenance_mut(
                usize::try_from(device.physical_device()).unwrap_or(0),
            );
            (*vk_ctx).act_dev =
                ptr::with_exposed_provenance_mut(usize::try_from(device.device()).unwrap_or(0));
            (*vk_ctx).device_features = sys::VkPhysicalDeviceFeatures2 {
                sType: VK_STYPE_FEATURES_2,
                pNext: (&raw mut (*storage_ptr).vk11).cast(),
                features: [0; 55],
            };
            (*vk_ctx).enabled_inst_extensions = exts.inst_ptr;
            (*vk_ctx).nb_enabled_inst_extensions = exts.inst_len;
            (*vk_ctx).enabled_dev_extensions = exts.dev_ptr;
            (*vk_ctx).nb_enabled_dev_extensions = exts.dev_len;
            let count = device.queues().len().min((*vk_ctx).qf.len());
            for (dst, src) in (*vk_ctx)
                .qf
                .iter_mut()
                .zip(device.queues().iter().take(count))
            {
                dst.idx = src.index.cast_signed();
                dst.num = src.count.cast_signed();
                dst.flags = src.flags;
                dst.video_caps = src.video_ops.cast_signed();
            }
            (*vk_ctx).nb_qf = c_int::try_from(count).unwrap_or(0);
        }
    }

    pub(super) fn open_vulkan(device: &VulkanDevice) -> Result<HardwareDevice, FfmpegError> {
        if device.get_proc_addr() == 0
            || device.instance() == 0
            || device.physical_device() == 0
            || device.device() == 0
        {
            return Err(FfmpegError::Ffmpeg {
                code: sys::AVERROR(sys::EINVAL),
            });
        }

        // SAFETY: `av_hwdevice_ctx_alloc` allocates a zeroed `AVHWDeviceContext` for Vulkan or returns null.
        let dev_ref_nn = non_null(unsafe {
            sys::av_hwdevice_ctx_alloc(sys::AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN)
        })?;
        let mut dev_ref = dev_ref_nn.as_ptr();

        let (storage_ptr, exts) = build_vulkan_storage(device);
        // SAFETY: `dev_ref` is freshly allocated and `storage_ptr` will be owned by `dev_ctx->free`.
        unsafe { populate_vulkan_device_ctx(dev_ref, device, storage_ptr, exts) };

        // SAFETY: `dev_ref` was allocated and populated above; on failure `av_buffer_unref` calls
        // `free_vulkan_device_storage`, dropping `storage_ptr` and calling `live::closed()`.
        let init_code = unsafe { sys::av_hwdevice_ctx_init(dev_ref) };
        if let Err(err) = check(init_code) {
            // SAFETY: `dev_ref` is owned here and not shared yet.
            unsafe { sys::av_buffer_unref(&raw mut dev_ref) };
            return Err(err);
        }

        live::opened();
        Ok(HardwareDevice {
            device_ref: dev_ref_nn,
            kind: HwKind::Vulkan,
        })
    }

    pub(super) fn open_vaapi(render_node: &Path) -> Result<HardwareDevice, FfmpegError> {
        let c_path = CString::new(render_node.as_os_str().as_encoded_bytes()).map_err(|_| {
            FfmpegError::Ffmpeg {
                code: sys::AVERROR(sys::EINVAL),
            }
        })?;
        let mut dev_ref: *mut sys::AVBufferRef = ptr::null_mut();
        // SAFETY: `c_path` is a valid NUL-terminated string; `av_hwdevice_ctx_create` writes `dev_ref` on success.
        let code = unsafe {
            sys::av_hwdevice_ctx_create(
                &raw mut dev_ref,
                sys::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
                c_path.as_ptr(),
                ptr::null_mut(),
                0,
            )
        };
        if let Err(err) = check(code) {
            if !dev_ref.is_null() {
                // SAFETY: defensive cleanup if FFmpeg left a partial buffer ref.
                unsafe { sys::av_buffer_unref(&raw mut dev_ref) };
            }
            return Err(err);
        }
        let device_ref = non_null(dev_ref)?;
        live::opened();
        Ok(HardwareDevice {
            device_ref,
            kind: HwKind::Vaapi,
        })
    }

    /// Converts a known `AVPixelFormat` integer back to the `ffmpeg-sys-next` enum without `transmute`.
    fn known_pix_fmt(raw: i32) -> sys::AVPixelFormat {
        use sys::AVPixelFormat as F;
        match raw {
            x if x == F::AV_PIX_FMT_VULKAN as i32 => F::AV_PIX_FMT_VULKAN,
            x if x == F::AV_PIX_FMT_VAAPI as i32 => F::AV_PIX_FMT_VAAPI,
            x if x == F::AV_PIX_FMT_YUV420P as i32 => F::AV_PIX_FMT_YUV420P,
            x if x == F::AV_PIX_FMT_YUVJ420P as i32 => F::AV_PIX_FMT_YUVJ420P,
            x if x == F::AV_PIX_FMT_YUV422P as i32 => F::AV_PIX_FMT_YUV422P,
            x if x == F::AV_PIX_FMT_YUVJ422P as i32 => F::AV_PIX_FMT_YUVJ422P,
            x if x == F::AV_PIX_FMT_YUV444P as i32 => F::AV_PIX_FMT_YUV444P,
            x if x == F::AV_PIX_FMT_YUVJ444P as i32 => F::AV_PIX_FMT_YUVJ444P,
            x if x == F::AV_PIX_FMT_YUV420P10LE as i32 => F::AV_PIX_FMT_YUV420P10LE,
            x if x == F::AV_PIX_FMT_YUV422P10LE as i32 => F::AV_PIX_FMT_YUV422P10LE,
            x if x == F::AV_PIX_FMT_YUV444P10LE as i32 => F::AV_PIX_FMT_YUV444P10LE,
            x if x == F::AV_PIX_FMT_YUV420P12LE as i32 => F::AV_PIX_FMT_YUV420P12LE,
            x if x == F::AV_PIX_FMT_YUV422P12LE as i32 => F::AV_PIX_FMT_YUV422P12LE,
            x if x == F::AV_PIX_FMT_YUV444P12LE as i32 => F::AV_PIX_FMT_YUV444P12LE,
            _ => F::AV_PIX_FMT_NONE,
        }
    }

    /// Configures a custom `AVVulkanFramesContext` with `wgpu`-compatible image usage and creation flags.
    unsafe fn configure_vulkan_frames(avctx: *mut sys::AVCodecContext) -> bool {
        let mut frames_ref: *mut sys::AVBufferRef = ptr::null_mut();
        // SAFETY: called from `get_format` with a live `avctx` and `hw_device_ctx`.
        let params_code = unsafe {
            sys::avcodec_get_hw_frames_parameters(
                avctx,
                (*avctx).hw_device_ctx,
                sys::AVPixelFormat::AV_PIX_FMT_VULKAN,
                &raw mut frames_ref,
            )
        };
        if params_code < 0 || frames_ref.is_null() {
            return false;
        }
        // SAFETY: `frames_ref` holds a freshly allocated, uninitialised `AVHWFramesContext` for Vulkan.
        unsafe {
            let frames_ctx: *mut sys::AVHWFramesContext = cast_aligned((*frames_ref).data);
            let vk_frames = (*frames_ctx).hwctx.cast::<sys::AVVulkanFramesContext>();
            (*vk_frames).usage =
                hw::vulkan_frames_usage((*vk_frames).usage.cast_unsigned()).cast_signed();
            (*vk_frames).img_flags = hw::vulkan_frames_img_flags();
            if sys::av_hwframe_ctx_init(frames_ref) < 0 {
                sys::av_buffer_unref(&raw mut frames_ref);
                return false;
            }
            if !(*avctx).hw_frames_ctx.is_null() {
                sys::av_buffer_unref(&raw mut (*avctx).hw_frames_ctx);
            }
            (*avctx).hw_frames_ctx = frames_ref;
        }
        true
    }

    pub(super) unsafe extern "C" fn get_format_callback(
        avctx: *mut sys::AVCodecContext,
        pix_fmts: *const sys::AVPixelFormat,
    ) -> sys::AVPixelFormat {
        guarded(sys::AVPixelFormat::AV_PIX_FMT_NONE, || {
            if avctx.is_null() || pix_fmts.is_null() {
                return sys::AVPixelFormat::AV_PIX_FMT_NONE;
            }
            let mut offered = [sys::AVPixelFormat::AV_PIX_FMT_NONE as i32; 64];
            let mut len = 0;
            let raw_fmts = pix_fmts.cast::<i32>();
            while len < offered.len() {
                // SAFETY: FFmpeg terminates `pix_fmts` with `AV_PIX_FMT_NONE`.
                let fmt = unsafe { raw_fmts.add(len).read() };
                if fmt == sys::AVPixelFormat::AV_PIX_FMT_NONE as i32 {
                    break;
                }
                offered[len] = fmt;
                len += 1;
            }
            let offered = &offered[..len];

            // SAFETY: `opaque` was set to `&HwCallbackState` in `install_hw_context` and stays live.
            let state_ptr = unsafe { (*avctx).opaque }.cast::<HwCallbackState>();
            let Some(state) = (unsafe { state_ptr.as_ref() }) else {
                return known_pix_fmt(hw::choose_fallback_sw_format(offered));
            };

            let wanted = match state.kind {
                HwKind::Vulkan => sys::AVPixelFormat::AV_PIX_FMT_VULKAN as i32,
                HwKind::Vaapi => sys::AVPixelFormat::AV_PIX_FMT_VAAPI as i32,
            };

            if let Some(chosen) = hw::choose_hw_format(offered, wanted) {
                let ok = match state.kind {
                    // SAFETY: `avctx` is live inside `get_format`.
                    HwKind::Vulkan => unsafe { configure_vulkan_frames(avctx) },
                    HwKind::Vaapi => true,
                };
                if ok {
                    state.format_seq.fetch_add(1, Ordering::Release);
                    state.hw_active.store(true, Ordering::Release);
                    return known_pix_fmt(chosen);
                }
            }

            state.hw_active.store(false, Ordering::Release);
            known_pix_fmt(hw::choose_fallback_sw_format(offered))
        })
    }

    pub(super) fn sync_and_map_vaapi(frame: &Frame, drm_map: &mut Option<Frame>) {
        if frame.raw().format != sys::AVPixelFormat::AV_PIX_FMT_VAAPI as i32 {
            return;
        }
        let mapped = match drm_map {
            Some(existing) => existing,
            None => match Frame::new() {
                Ok(fresh) => drm_map.insert(fresh),
                Err(_) => return,
            },
        };
        let dst_ptr = mapped.as_mut_ptr();
        // SAFETY: `dst_ptr` is an unreffed `AVFrame`; setting `format` to `AV_PIX_FMT_DRM_PRIME` tells
        // `av_hwframe_map` to call `vaSyncSurface` and export the surface as separate DRM PRIME layers.
        unsafe {
            (*dst_ptr).format = sys::AVPixelFormat::AV_PIX_FMT_DRM_PRIME as i32;
            if sys::av_hwframe_map(dst_ptr, frame.raw(), sys::AV_HWFRAME_MAP_READ as c_int) < 0 {
                sys::av_frame_unref(dst_ptr);
            }
        }
    }

    struct VulkanUnlockGuard {
        frames_ctx: *mut sys::AVHWFramesContext,
        vkf: *mut sys::AVVkFrame,
        unlock: Option<unsafe extern "C" fn(*mut sys::AVHWFramesContext, *mut sys::AVVkFrame)>,
    }

    impl Drop for VulkanUnlockGuard {
        fn drop(&mut self) {
            if let Some(unlock) = self.unlock {
                // SAFETY: `frames_ctx` and `vkf` remain live for the duration of `with_locked`.
                unsafe { unlock(self.frames_ctx, self.vkf) };
            }
        }
    }

    fn vulkan_lock_fn(
        context: usize,
        callback: &mut dyn FnMut(VulkanLockedFrame) -> Option<VulkanCommit>,
    ) {
        let raw_ptr = ptr::with_exposed_provenance::<sys::AVFrame>(context);
        // SAFETY: `VulkanSurface::new` guarantees `context` is the live `AVFrame` address for `'a`.
        unsafe {
            let frames_ref = (*raw_ptr).hw_frames_ctx;
            let frames_ctx: *mut sys::AVHWFramesContext = cast_aligned((*frames_ref).data);
            let vk_frames = (*frames_ctx).hwctx.cast::<sys::AVVulkanFramesContext>();
            let vkf: *mut sys::AVVkFrame = cast_aligned((*raw_ptr).data[0]);

            if let Some(lock) = (*vk_frames).lock_frame {
                lock(frames_ctx, vkf);
            }
            let _unlock = VulkanUnlockGuard {
                frames_ctx,
                vkf,
                unlock: (*vk_frames).unlock_frame,
            };

            let locked = VulkanLockedFrame {
                image: (*vkf).img[0],
                vk_format: (*vk_frames).format[0],
                layout: (*vkf).layout[0],
                semaphore: (*vkf).sem[0],
                wait_value: (*vkf).sem_value[0],
            };
            if let Some(commit) = callback(locked) {
                (*vkf).layout[0] = commit.new_layout;
                (*vkf).access[0] = commit.new_access;
                (*vkf).sem_value[0] = commit.signal_value;
            }
        }
    }

    fn extract_vulkan_surface<'a>(
        raw: &'a sys::AVFrame,
        frames_ctx: &sys::AVHWFramesContext,
        coded_size: (u32, u32),
        crop: koma_core::hw::CropRect,
        pool_id: u64,
    ) -> Option<HwSurface<'a>> {
        let format = hw::semi_planar_from_sw_format(frames_ctx.sw_format as i32)?;
        let vkf = NonNull::new(cast_aligned::<sys::AVVkFrame>(raw.data[0]))?;
        let dev_ctx = NonNull::new(frames_ctx.device_ctx)?;
        // SAFETY: `vkf` and `dev_ctx` belong to the live Vulkan `AVFrame` and its device context.
        let (image, vk_device) = unsafe {
            let vk_dev = (*dev_ctx.as_ptr())
                .hwctx
                .cast::<sys::AVVulkanDeviceContext>();
            ((*vkf.as_ptr()).img[0], (*vk_dev).act_dev.addr() as u64)
        };
        if image == 0 || vk_device == 0 {
            return None;
        }
        let context = ptr::from_ref(raw).expose_provenance();
        // SAFETY: `context` points to `raw`'s live `AVFrame` for `'a`, `vulkan_lock_fn` invokes the
        // callback once under FFmpeg's frame lock and always unlocks via `VulkanUnlockGuard`, and
        // `crop.fits_in(coded_size.0, coded_size.1)` was checked by `crop_from_raw`.
        let surface = unsafe {
            VulkanSurface::new(
                SurfaceId {
                    pool_id,
                    handle: image,
                },
                vk_device,
                format,
                coded_size,
                crop,
                context,
                vulkan_lock_fn,
            )
        };
        Some(HwSurface::Vulkan(surface))
    }

    fn extract_vaapi_surface<'a>(
        raw: &'a sys::AVFrame,
        drm_map: Option<&'a Frame>,
        coded_size: (u32, u32),
        crop: koma_core::hw::CropRect,
        pool_id: u64,
    ) -> Option<HwSurface<'a>> {
        let mapped = drm_map?;
        let mapped_raw = mapped.raw();
        if mapped_raw.format != sys::AVPixelFormat::AV_PIX_FMT_DRM_PRIME as i32 {
            return None;
        }
        let desc_ptr = NonNull::new(cast_aligned::<sys::AVDRMFrameDescriptor>(
            mapped_raw.data[0],
        ))?;
        // SAFETY: `desc_ptr` is owned by `mapped` for `'a`.
        let desc = unsafe { desc_ptr.as_ref() };

        let nb_objects = usize::try_from(desc.nb_objects)
            .ok()?
            .min(desc.objects.len());
        let mut objects = [RawDrmObject::default(); 4];
        for (dst, src) in objects.iter_mut().zip(desc.objects.iter().take(nb_objects)) {
            *dst = RawDrmObject {
                fd: src.fd,
                size: u64::try_from(src.size).ok()?,
                modifier: src.format_modifier,
            };
        }

        let nb_layers = usize::try_from(desc.nb_layers).ok()?.min(desc.layers.len());
        let mut layers = [RawDrmLayer::default(); 4];
        for (dst, src) in layers.iter_mut().zip(desc.layers.iter().take(nb_layers)) {
            let nb_planes = usize::try_from(src.nb_planes).ok()?.min(src.planes.len());
            let mut planes = [RawDrmPlane::default(); 4];
            for (pdst, psrc) in planes.iter_mut().zip(src.planes.iter().take(nb_planes)) {
                *pdst = RawDrmPlane {
                    object_index: psrc.object_index,
                    offset: psrc.offset,
                    pitch: psrc.pitch,
                };
            }
            *dst = RawDrmLayer {
                format: src.format,
                nb_planes,
                planes,
            };
        }

        let (format, specs) = hw::map_drm_layers(&objects[..nb_objects], &layers[..nb_layers])?;
        let dma_layers = specs.map(|spec| DmaBufLayer {
            // SAFETY: `spec.fd` is a validated open DMA-BUF fd owned by `mapped` for lifetime `'a`.
            fd: unsafe { BorrowedFd::borrow_raw(spec.fd) },
            drm_fourcc: spec.drm_fourcc,
            modifier: spec.modifier,
            offset: spec.offset,
            pitch: spec.pitch,
            object_size: spec.object_size,
        });
        let handle = raw.data[3].addr() as u64;
        Some(HwSurface::DmaBuf(DmaBufSurface {
            id: SurfaceId { pool_id, handle },
            format,
            coded_size,
            crop,
            layers: dma_layers,
        }))
    }

    pub(super) fn extract_hw_surface<'a>(
        frame: &'a Frame,
        drm_map: Option<&'a Frame>,
        pool_id: u64,
    ) -> Option<HwSurface<'a>> {
        if pool_id == 0 {
            return None;
        }
        let raw = frame.raw();
        let frames_ref = NonNull::new(raw.hw_frames_ctx)?;
        // SAFETY: `frames_ref` is owned by `frame` for `'a`.
        let frames_ctx =
            unsafe { &*cast_aligned::<sys::AVHWFramesContext>((*frames_ref.as_ptr()).data) };
        let crop = hw::crop_from_raw(
            frames_ctx.width,
            frames_ctx.height,
            raw.width,
            raw.height,
            raw.crop_left,
            raw.crop_top,
        )?;
        let coded_size = (
            u32::try_from(frames_ctx.width).ok()?,
            u32::try_from(frames_ctx.height).ok()?,
        );

        if raw.format == sys::AVPixelFormat::AV_PIX_FMT_VULKAN as i32 {
            return extract_vulkan_surface(raw, frames_ctx, coded_size, crop, pool_id);
        }
        if raw.format == sys::AVPixelFormat::AV_PIX_FMT_VAAPI as i32 {
            return extract_vaapi_surface(raw, drm_map, coded_size, crop, pool_id);
        }
        None
    }
}
