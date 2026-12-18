//! Hardware capability tokens and surface descriptors shared between `koma-render` and `koma-ffmpeg`
//! ([ADR-0049](../../docs/adr/0049-unforgeable-hardware-tokens-in-core.md)).
//!
//! This module contains zero `unsafe` operations, FFI calls, or IO: `unsafe` appears only on the seal
//! constructors [`VulkanDevice::new`] and [`VulkanSurface::new`] so crates that forbid `unsafe` (`koma-player`,
//! `koma-viewer`) can carry hardware tokens safely without forging raw driver handles.

use std::ffi::CStr;
use std::marker::PhantomData;

/// Semi-planar 4:2:0 YUV pixel layouts produced by hardware video decoders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SemiPlanarFormat {
    /// 8-bit 4:2:0 semi-planar YUV (`Y` plane plus interleaved `CbCr` plane).
    Nv12,
    /// 10-bit 4:2:0 semi-planar YUV stored in the upper 10 bits of 16-bit components.
    P010,
}

impl SemiPlanarFormat {
    /// Number of significant bits per component (8 for [`Self::Nv12`], 10 for [`Self::P010`]).
    #[must_use]
    pub const fn bit_depth(self) -> u32 {
        match self {
            Self::Nv12 => 8,
            Self::P010 => 10,
        }
    }

    /// Bytes occupied by each sample component in memory (1 for [`Self::Nv12`], 2 for [`Self::P010`]).
    #[must_use]
    pub const fn bytes_per_component(self) -> usize {
        match self {
            Self::Nv12 => 1,
            Self::P010 => 2,
        }
    }

    /// Chroma plane width and height in texels for a surface of `coded_width` by `coded_height` luma samples.
    #[must_use]
    pub const fn chroma_dimensions(coded_width: u32, coded_height: u32) -> (u32, u32) {
        (coded_width.div_ceil(2), coded_height.div_ceil(2))
    }
}

/// Visible pixel rectangle within a hardware surface's coded dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CropRect {
    /// Horizontal offset in luma texels from the coded origin.
    pub left: u32,
    /// Vertical offset in luma texels from the coded origin.
    pub top: u32,
    /// Visible width in luma texels.
    pub width: u32,
    /// Visible height in luma texels.
    pub height: u32,
}

impl CropRect {
    /// A crop covering the full `width` by `height` frame starting at `(0, 0)`.
    #[must_use]
    pub const fn full(width: u32, height: u32) -> Self {
        Self {
            left: 0,
            top: 0,
            width,
            height,
        }
    }

    /// Whether the crop is non-empty (`width > 0` and `height > 0`) and lies inside `(coded_width, coded_height)`.
    #[must_use]
    pub const fn fits_in(self, coded_width: u32, coded_height: u32) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        let Some(right) = self.left.checked_add(self.width) else {
            return false;
        };
        let Some(bottom) = self.top.checked_add(self.height) else {
            return false;
        };
        right <= coded_width && bottom <= coded_height
    }
}

/// Import-cache key combining a monotonic decoder pool identifier with the driver surface handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SurfaceId {
    /// Monotonic identifier of the decoder frame pool (`AVHWFramesContext`), preventing recycled handle
    /// collisions across streams.
    pub pool_id: u64,
    /// Driver-level surface handle within the pool (such as a `VkImage` handle or `VASurfaceID`).
    pub handle: u64,
}

/// Vulkan queue family descriptor passed from `koma-render` to `koma-ffmpeg`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanQueueFamily {
    /// Queue family index on the physical device.
    pub index: u32,
    /// Number of queues enabled in this family.
    pub count: u32,
    /// `VkQueueFlags` bitmask for this queue family as exposed to FFmpeg (zero for a sharing-only graphics entry).
    pub flags: u32,
    /// `VkVideoCodecOperationFlagsKHR` bitmask supported by this queue family as exposed to FFmpeg (zero for a
    /// sharing-only graphics entry).
    pub video_ops: u32,
}

/// Raw handles and capability metadata used to construct a [`VulkanDevice`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VulkanDeviceParts {
    /// Raw address of `vkGetInstanceProcAddr` (`PFN_vkGetInstanceProcAddr`).
    pub get_proc_addr: usize,
    /// Raw `VkInstance` handle.
    pub instance: u64,
    /// Raw `VkPhysicalDevice` handle.
    pub physical_device: u64,
    /// Raw `VkDevice` handle.
    pub device: u64,
    /// Enabled Vulkan instance extension names.
    pub instance_extensions: Vec<&'static CStr>,
    /// Enabled Vulkan device extension names.
    pub device_extensions: Vec<&'static CStr>,
    /// Ordered queue families enabled on the device and exposed to FFmpeg; a trailing sharing-only graphics entry
    /// may have its `flags` and `video_ops` zeroed.
    pub queues: Vec<VulkanQueueFamily>,
    /// Whether `VK_KHR_video_maintenance1` is enabled on the device.
    pub has_video_maintenance1: bool,
    /// Whether `VK_KHR_video_maintenance2` is enabled on the device.
    pub has_video_maintenance2: bool,
    /// Whether `VK_KHR_video_decode_vp9` is enabled on the device.
    pub has_vp9_decode: bool,
}

/// Unforgeable capability token carrying the shared Vulkan device opened by `koma-render`.
#[derive(Clone, Debug)]
pub struct VulkanDevice {
    get_proc_addr: usize,
    instance: u64,
    physical_device: u64,
    device: u64,
    instance_extensions: Vec<&'static CStr>,
    device_extensions: Vec<&'static CStr>,
    queues: Vec<VulkanQueueFamily>,
    has_video_maintenance1: bool,
    has_video_maintenance2: bool,
    has_vp9_decode: bool,
}

impl VulkanDevice {
    /// Seals a set of validated Vulkan handles and enabled capabilities into a [`VulkanDevice`].
    ///
    /// # Safety
    /// The caller must ensure that:
    /// - `parts.get_proc_addr` is a valid non-null `PFN_vkGetInstanceProcAddr` function pointer.
    /// - `parts.instance`, `parts.physical_device`, and `parts.device` are live, non-null Vulkan handles that
    ///   remain valid and thread-safe for as long as this token or any derived decoder device is used.
    /// - `parts.instance_extensions`, `parts.device_extensions`, `parts.queues`, and the feature flags
    ///   accurately describe the extensions, queues, and features enabled on those handles.
    #[must_use]
    pub unsafe fn new(parts: VulkanDeviceParts) -> Self {
        Self {
            get_proc_addr: parts.get_proc_addr,
            instance: parts.instance,
            physical_device: parts.physical_device,
            device: parts.device,
            instance_extensions: parts.instance_extensions,
            device_extensions: parts.device_extensions,
            queues: parts.queues,
            has_video_maintenance1: parts.has_video_maintenance1,
            has_video_maintenance2: parts.has_video_maintenance2,
            has_vp9_decode: parts.has_vp9_decode,
        }
    }

    /// Raw address of `vkGetInstanceProcAddr`.
    #[must_use]
    pub fn get_proc_addr(&self) -> usize {
        self.get_proc_addr
    }

    /// Raw `VkInstance` handle.
    #[must_use]
    pub fn instance(&self) -> u64 {
        self.instance
    }

    /// Raw `VkPhysicalDevice` handle.
    #[must_use]
    pub fn physical_device(&self) -> u64 {
        self.physical_device
    }

    /// Raw `VkDevice` handle.
    #[must_use]
    pub fn device(&self) -> u64 {
        self.device
    }

    /// Enabled Vulkan instance extension names.
    #[must_use]
    pub fn instance_extensions(&self) -> &[&'static CStr] {
        &self.instance_extensions
    }

    /// Enabled Vulkan device extension names.
    #[must_use]
    pub fn device_extensions(&self) -> &[&'static CStr] {
        &self.device_extensions
    }

    /// Queue families enabled on the device.
    #[must_use]
    pub fn queues(&self) -> &[VulkanQueueFamily] {
        &self.queues
    }

    /// Whether `VK_KHR_video_maintenance1` is enabled.
    #[must_use]
    pub fn has_video_maintenance1(&self) -> bool {
        self.has_video_maintenance1
    }

    /// Whether `VK_KHR_video_maintenance2` is enabled.
    #[must_use]
    pub fn has_video_maintenance2(&self) -> bool {
        self.has_video_maintenance2
    }

    /// Whether `VK_KHR_video_decode_vp9` is enabled.
    #[must_use]
    pub fn has_vp9_decode(&self) -> bool {
        self.has_vp9_decode
    }
}

/// Snapshot of a locked `AVVkFrame` exposed inside [`VulkanSurface::with_locked`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanLockedFrame {
    /// Raw `VkImage` handle.
    pub image: u64,
    /// Vulkan `VkFormat` value of the image.
    pub vk_format: i32,
    /// Current `VkImageLayout` value of the image at lock acquisition.
    pub layout: i32,
    /// Raw timeline `VkSemaphore` handle protecting access to the image.
    pub semaphore: u64,
    /// Timeline semaphore counter value to wait on before sampling `image`.
    pub wait_value: u64,
}

/// State transition written back to `AVVkFrame` when a [`VulkanSurface::with_locked`] submission succeeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VulkanCommit {
    /// New `VkImageLayout` value left on the image after submission.
    pub new_layout: i32,
    /// New `VkAccessFlags2` (or `VkAccessFlags`) mask left on the image.
    pub new_access: u64,
    /// Timeline semaphore counter value signaled when the submission finishes.
    pub signal_value: u64,
}

/// Unforgeable token borrowing a decoded Vulkan Video frame for zero-copy import into `koma-render`.
#[derive(Debug)]
pub struct VulkanSurface<'a> {
    id: SurfaceId,
    device: u64,
    format: SemiPlanarFormat,
    coded_size: (u32, u32),
    crop: CropRect,
    context: usize,
    lock_fn: fn(usize, &mut dyn FnMut(VulkanLockedFrame) -> Option<VulkanCommit>),
    _borrow: PhantomData<&'a ()>,
}

impl VulkanSurface<'_> {
    /// Seals a borrowed Vulkan Video surface handle and its lock/unlock callback for lifetime `'a`.
    ///
    /// # Safety
    /// The caller must ensure that:
    /// - `context` remains valid to pass to `lock_fn` (and safe to share across threads) for the entire
    ///   lifetime `'a`.
    /// - `lock_fn` is safe to call with `context` during `'a`, invokes the supplied closure **exactly once**
    ///   while holding the frame lock, yields valid Vulkan handles belonging to `device`, and always releases
    ///   the frame lock before returning.
    /// - `device`, `format`, `coded_size`, and `crop` match the underlying surface (`crop.fits_in` holds).
    #[must_use]
    pub unsafe fn new(
        id: SurfaceId,
        device: u64,
        format: SemiPlanarFormat,
        coded_size: (u32, u32),
        crop: CropRect,
        context: usize,
        lock_fn: fn(usize, &mut dyn FnMut(VulkanLockedFrame) -> Option<VulkanCommit>),
    ) -> Self {
        Self {
            id,
            device,
            format,
            coded_size,
            crop,
            context,
            lock_fn,
            _borrow: PhantomData,
        }
    }

    /// Pool and driver handle key for import caching.
    #[must_use]
    pub fn id(&self) -> SurfaceId {
        self.id
    }

    /// Raw `VkDevice` handle that owns this surface's `VkImage` and timeline `VkSemaphore`.
    #[must_use]
    pub fn device(&self) -> u64 {
        self.device
    }

    /// Semi-planar pixel format of the decoded surface.
    #[must_use]
    pub fn format(&self) -> SemiPlanarFormat {
        self.format
    }

    /// Coded luma dimensions `(width, height)` in texels.
    #[must_use]
    pub fn coded_size(&self) -> (u32, u32) {
        self.coded_size
    }

    /// Visible sub-rectangle inside [`Self::coded_size`].
    #[must_use]
    pub fn crop(&self) -> CropRect {
        self.crop
    }

    /// Acquires the driver lock for this frame, runs `f` with the locked frame snapshot, and commits any
    /// returned state transition before unlocking.
    ///
    /// # Panics
    /// Panics if the `lock_fn` supplied to [`VulkanSurface::new`] violates its safety contract by failing to
    /// invoke the callback or by invoking it more than once.
    pub fn with_locked<R>(
        &self,
        f: impl FnOnce(VulkanLockedFrame) -> (R, Option<VulkanCommit>),
    ) -> R {
        let mut f = Some(f);
        let mut out = None;
        (self.lock_fn)(self.context, &mut |frame| {
            #[allow(clippy::expect_used)]
            // invariant: VulkanSurface::new contract guarantees lock_fn invokes the callback once
            let func = f.take().expect("invariant: lock_fn invokes callback once");
            let (result, commit) = func(frame);
            out = Some(result);
            commit
        });
        #[allow(clippy::expect_used)]
        // invariant: VulkanSurface::new contract guarantees lock_fn invokes the callback once
        out.expect("invariant: lock_fn must invoke callback")
    }
}

/// One plane of a borrowed `DRM_PRIME` DMA-BUF export on Unix.
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
pub struct DmaBufLayer<'a> {
    /// Borrowed DMA-BUF file descriptor for this plane.
    pub fd: std::os::fd::BorrowedFd<'a>,
    /// DRM fourcc format code of the plane (`R8`, `GR88`, `R16`, `GR32`, `NV12`, or `P010`).
    pub drm_fourcc: u32,
    /// DRM format modifier describing tiling/compression.
    pub modifier: u64,
    /// Byte offset of this plane within `fd`.
    pub offset: u64,
    /// Row stride in bytes for this plane.
    pub pitch: u32,
    /// Size of the underlying DRM memory object in bytes.
    pub object_size: u64,
}

/// Safe descriptor for a two-plane `DRM_PRIME` DMA-BUF surface borrowing a decoded frame on Unix.
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
pub struct DmaBufSurface<'a> {
    /// Pool and driver handle key for import caching.
    pub id: SurfaceId,
    /// Semi-planar pixel format of the surface.
    pub format: SemiPlanarFormat,
    /// Coded luma dimensions `(width, height)` in texels.
    pub coded_size: (u32, u32),
    /// Visible sub-rectangle inside `coded_size`.
    pub crop: CropRect,
    /// Borrowed luma (`[0]`) and interleaved chroma (`[1]`) DMA-BUF layers.
    pub layers: [DmaBufLayer<'a>; 2],
}

/// Hardware-decoded video surface borrowed from a decoder frame for zero-copy GPU sampling.
#[derive(Debug)]
pub enum HwSurface<'a> {
    /// Native Vulkan Video surface sharing `VkDevice` with `koma-render`.
    Vulkan(VulkanSurface<'a>),
    /// Linux VA-API / `DRM_PRIME` DMA-BUF two-layer surface.
    #[cfg(unix)]
    DmaBuf(DmaBufSurface<'a>),
}

impl HwSurface<'_> {
    /// Pool and driver handle key for import caching.
    #[must_use]
    pub fn id(&self) -> SurfaceId {
        match self {
            Self::Vulkan(surface) => surface.id(),
            #[cfg(unix)]
            Self::DmaBuf(surface) => surface.id,
        }
    }

    /// Semi-planar pixel format of the surface.
    #[must_use]
    pub fn format(&self) -> SemiPlanarFormat {
        match self {
            Self::Vulkan(surface) => surface.format(),
            #[cfg(unix)]
            Self::DmaBuf(surface) => surface.format,
        }
    }

    /// Coded luma dimensions `(width, height)` in texels.
    #[must_use]
    pub fn coded_size(&self) -> (u32, u32) {
        match self {
            Self::Vulkan(surface) => surface.coded_size(),
            #[cfg(unix)]
            Self::DmaBuf(surface) => surface.coded_size,
        }
    }

    /// Visible sub-rectangle inside [`Self::coded_size`].
    #[must_use]
    pub fn crop(&self) -> CropRect {
        match self {
            Self::Vulkan(surface) => surface.crop(),
            #[cfg(unix)]
            Self::DmaBuf(surface) => surface.crop,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn semi_planar_format_reports_bit_depth_bytes_and_halved_chroma() {
        assert_eq!(SemiPlanarFormat::Nv12.bit_depth(), 8);
        assert_eq!(SemiPlanarFormat::Nv12.bytes_per_component(), 1);
        assert_eq!(SemiPlanarFormat::P010.bit_depth(), 10);
        assert_eq!(SemiPlanarFormat::P010.bytes_per_component(), 2);
        assert_eq!(SemiPlanarFormat::chroma_dimensions(0, 0), (0, 0));
        assert_eq!(SemiPlanarFormat::chroma_dimensions(1, 3), (1, 2));
        assert_eq!(SemiPlanarFormat::chroma_dimensions(1919, 1079), (960, 540));
        assert_eq!(SemiPlanarFormat::chroma_dimensions(1920, 1088), (960, 544));
    }

    #[test]
    fn crop_rect_rejects_empty_overflow_and_out_of_bounds_boxes() {
        let full = CropRect::full(1920, 1080);
        assert_eq!(
            full,
            CropRect {
                left: 0,
                top: 0,
                width: 1920,
                height: 1080,
            }
        );
        assert!(full.fits_in(1920, 1088));

        assert!(
            !CropRect {
                left: 0,
                top: 0,
                width: 0,
                height: 1080,
            }
            .fits_in(1920, 1088)
        );
        assert!(
            !CropRect {
                left: 0,
                top: 0,
                width: 1920,
                height: 0,
            }
            .fits_in(1920, 1088)
        );
        assert!(!CropRect::full(0, 0).fits_in(1920, 1088));

        assert!(
            CropRect {
                left: 8,
                top: 4,
                width: 1912,
                height: 1000,
            }
            .fits_in(1920, 1088)
        );
        assert!(
            CropRect {
                left: 4,
                top: 8,
                width: 1000,
                height: 1080,
            }
            .fits_in(1920, 1088)
        );
        assert!(
            CropRect {
                left: 8,
                top: 8,
                width: 1912,
                height: 1080,
            }
            .fits_in(1920, 1088)
        );

        assert!(
            !CropRect {
                left: 8,
                top: 0,
                width: 1913,
                height: 1080,
            }
            .fits_in(1920, 1088)
        );
        assert!(
            !CropRect {
                left: 0,
                top: 8,
                width: 1920,
                height: 1081,
            }
            .fits_in(1920, 1088)
        );
        assert!(
            !CropRect {
                left: u32::MAX,
                top: 0,
                width: 1,
                height: 1,
            }
            .fits_in(u32::MAX, u32::MAX)
        );
        assert!(
            !CropRect {
                left: 0,
                top: u32::MAX,
                width: 1,
                height: 1,
            }
            .fits_in(u32::MAX, u32::MAX)
        );
    }

    #[test]
    fn vulkan_device_preserves_every_sealed_part() {
        let queues = vec![
            VulkanQueueFamily {
                index: 0,
                count: 2,
                flags: 0x0f,
                video_ops: 0,
            },
            VulkanQueueFamily {
                index: 3,
                count: 1,
                flags: 0x20,
                video_ops: 0x07,
            },
        ];
        let instance_extensions = vec![c"VK_KHR_surface", c"VK_KHR_wayland_surface"];
        let device_extensions = vec![c"VK_KHR_video_queue", c"VK_KHR_video_decode_queue"];

        // SAFETY: test-only synthetic handles; never dereferenced or passed to Vulkan.
        let device = unsafe {
            VulkanDevice::new(VulkanDeviceParts {
                get_proc_addr: 0x1234_5678,
                instance: 11,
                physical_device: 22,
                device: 33,
                instance_extensions: instance_extensions.clone(),
                device_extensions: device_extensions.clone(),
                queues: queues.clone(),
                has_video_maintenance1: true,
                has_video_maintenance2: false,
                has_vp9_decode: false,
            })
        };

        let cloned = device.clone();
        assert_eq!(cloned.get_proc_addr(), 0x1234_5678);
        assert_eq!(cloned.instance(), 11);
        assert_eq!(cloned.physical_device(), 22);
        assert_eq!(cloned.device(), 33);
        assert_eq!(cloned.instance_extensions(), instance_extensions.as_slice());
        assert_eq!(cloned.device_extensions(), device_extensions.as_slice());
        assert_eq!(cloned.queues(), queues.as_slice());
        assert!(cloned.has_video_maintenance1());
        assert!(!cloned.has_video_maintenance2());
        assert!(!cloned.has_vp9_decode());

        for (m1, m2, vp9) in [
            (false, false, false),
            (false, true, false),
            (false, false, true),
            (true, true, true),
        ] {
            // SAFETY: test-only synthetic handles; never dereferenced or passed to Vulkan.
            let dev = unsafe {
                VulkanDevice::new(VulkanDeviceParts {
                    get_proc_addr: 1,
                    instance: 2,
                    physical_device: 3,
                    device: 4,
                    instance_extensions: vec![],
                    device_extensions: vec![],
                    queues: vec![],
                    has_video_maintenance1: m1,
                    has_video_maintenance2: m2,
                    has_vp9_decode: vp9,
                })
            };
            assert_eq!(dev.has_video_maintenance1(), m1);
            assert_eq!(dev.has_video_maintenance2(), m2);
            assert_eq!(dev.has_vp9_decode(), vp9);
        }
    }

    #[derive(Clone, Copy)]
    struct TestLockState {
        expected_context: usize,
        frame: VulkanLockedFrame,
        committed: Option<VulkanCommit>,
        calls: usize,
    }

    thread_local! {
        static TEST_LOCK_STATE: RefCell<Option<TestLockState>> = const { RefCell::new(None) };
    }

    fn test_lock_fn(
        context: usize,
        callback: &mut dyn FnMut(VulkanLockedFrame) -> Option<VulkanCommit>,
    ) {
        let frame = TEST_LOCK_STATE.with(|slot| {
            let mut guard = slot.borrow_mut();
            let state = guard.as_mut().unwrap();
            assert_eq!(context, state.expected_context);
            state.calls += 1;
            state.frame
        });
        let commit = callback(frame);
        if let Some(commit) = commit {
            TEST_LOCK_STATE.with(|slot| {
                let mut guard = slot.borrow_mut();
                guard.as_mut().unwrap().committed = Some(commit);
            });
        }
    }

    #[test]
    fn vulkan_surface_forwards_locked_frame_and_optional_commit() {
        let expected_frame = VulkanLockedFrame {
            image: 700,
            vk_format: 100_015_600,
            layout: 2,
            semaphore: 800,
            wait_value: 9,
        };
        let expected_commit = VulkanCommit {
            new_layout: 5,
            new_access: 0x0000_0020,
            signal_value: 10,
        };
        TEST_LOCK_STATE.with(|slot| {
            *slot.borrow_mut() = Some(TestLockState {
                expected_context: 0x5555_aaaa,
                frame: expected_frame,
                committed: None,
                calls: 0,
            });
        });

        let id = SurfaceId {
            pool_id: 7,
            handle: 42,
        };
        let crop = CropRect {
            left: 8,
            top: 4,
            width: 1904,
            height: 1080,
        };
        // SAFETY: test-only synthetic surface and thread-local callback; valid for this function.
        let surface = unsafe {
            VulkanSurface::new(
                id,
                99,
                SemiPlanarFormat::Nv12,
                (1920, 1088),
                crop,
                0x5555_aaaa,
                test_lock_fn,
            )
        };

        assert_eq!(surface.id(), id);
        assert_eq!(surface.device(), 99);
        assert_eq!(surface.format(), SemiPlanarFormat::Nv12);
        assert_eq!(surface.coded_size(), (1920, 1088));
        assert_eq!(surface.crop(), crop);

        let returned_none = surface.with_locked(|locked| {
            assert_eq!(locked, expected_frame);
            ("first", None)
        });
        assert_eq!(returned_none, "first");
        TEST_LOCK_STATE.with(|slot| {
            let guard = slot.borrow();
            let state = guard.as_ref().unwrap();
            assert_eq!(state.calls, 1);
            assert_eq!(state.committed, None);
        });

        let returned_some = surface.with_locked(|locked| {
            assert_eq!(locked, expected_frame);
            (42_u32, Some(expected_commit))
        });
        assert_eq!(returned_some, 42);
        TEST_LOCK_STATE.with(|slot| {
            let guard = slot.borrow();
            let state = guard.as_ref().unwrap();
            assert_eq!(state.calls, 2);
            assert_eq!(state.committed, Some(expected_commit));
        });

        let returned_after = surface.with_locked(|locked| {
            assert_eq!(locked, expected_frame);
            (99_u32, None)
        });
        assert_eq!(returned_after, 99);
        TEST_LOCK_STATE.with(|slot| {
            let guard = slot.borrow();
            let state = guard.as_ref().unwrap();
            assert_eq!(state.calls, 3);
            assert_eq!(state.committed, Some(expected_commit));
        });

        let hw = HwSurface::Vulkan(surface);
        assert_eq!(hw.id(), id);
        assert_eq!(hw.format(), SemiPlanarFormat::Nv12);
        assert_eq!(hw.coded_size(), (1920, 1088));
        assert_eq!(hw.crop(), crop);
    }

    #[cfg(unix)]
    #[test]
    fn dmabuf_surface_borrows_fds_and_exposes_common_metadata() {
        use std::os::fd::{AsFd, AsRawFd};
        use std::os::unix::net::UnixStream;

        let (left_sock, right_sock) = UnixStream::pair().unwrap();
        let layers = [
            DmaBufLayer {
                fd: left_sock.as_fd(),
                drm_fourcc: 0x2036_3152,
                modifier: 0x0200_0000_0000_0001,
                offset: 0,
                pitch: 7680,
                object_size: 16_711_680,
            },
            DmaBufLayer {
                fd: right_sock.as_fd(),
                drm_fourcc: 0x3233_5247,
                modifier: 0x0200_0000_0000_0001,
                offset: 16_711_680,
                pitch: 7680,
                object_size: 8_355_840,
            },
        ];
        let id = SurfaceId {
            pool_id: 19,
            handle: 88,
        };
        let crop = CropRect {
            left: 16,
            top: 8,
            width: 3824,
            height: 2160,
        };
        let surface = DmaBufSurface {
            id,
            format: SemiPlanarFormat::P010,
            coded_size: (3840, 2176),
            crop,
            layers,
        };
        let copied = surface;
        let hw = HwSurface::DmaBuf(copied);
        assert_eq!(hw.id(), id);
        assert_eq!(hw.format(), SemiPlanarFormat::P010);
        assert_eq!(hw.coded_size(), (3840, 2176));
        assert_eq!(hw.crop(), crop);
        assert!(format!("{hw:?}").contains("DmaBuf"));

        assert_eq!(
            surface.layers[0].fd.as_raw_fd(),
            left_sock.as_fd().as_raw_fd()
        );
        assert_eq!(surface.layers[0].drm_fourcc, 0x2036_3152);
        assert_eq!(surface.layers[0].modifier, 0x0200_0000_0000_0001);
        assert_eq!(surface.layers[0].offset, 0);
        assert_eq!(surface.layers[0].pitch, 7680);
        assert_eq!(surface.layers[0].object_size, 16_711_680);

        assert_eq!(
            surface.layers[1].fd.as_raw_fd(),
            right_sock.as_fd().as_raw_fd()
        );
        assert_eq!(surface.layers[1].drm_fourcc, 0x3233_5247);
        assert_eq!(surface.layers[1].modifier, 0x0200_0000_0000_0001);
        assert_eq!(surface.layers[1].offset, 16_711_680);
        assert_eq!(surface.layers[1].pitch, 7680);
        assert_eq!(surface.layers[1].object_size, 8_355_840);
    }

    #[test]
    fn types_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<VulkanDevice>();
        assert_send_sync::<VulkanSurface<'_>>();
        assert_send_sync::<HwSurface<'_>>();
        #[cfg(unix)]
        {
            assert_send_sync::<DmaBufLayer<'_>>();
            assert_send_sync::<DmaBufSurface<'_>>();
        }
    }
}
