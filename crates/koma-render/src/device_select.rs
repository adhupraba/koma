//! Pure adapter selection, Linux hardware-decode capability decisions, DRM render-node matching,
//! Vulkan queue/extension filtering, and import-cache eviction rules (step 5 design, section 6.5).
//!
//! Every decision in this module is pure Rust with zero `unsafe`, zero IO, and zero driver calls so it
//! is 100% covered and mutation-tested on Linux, Windows, and macOS.

// In step 5b the HAL callers of Linux-specific pure helpers live under `#[cfg(target_os = "linux")]` in
// `interop::linux_shim`; keeping these items compiled unconditionally ensures Windows and macOS CI run their
// unit and mutation tests.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::ffi::CStr;
use std::path::PathBuf;

use koma_core::hw::{CropRect, SemiPlanarFormat, SurfaceId, VulkanQueueFamily};

use crate::frame::RenderError;

/// PCI vendor ID for NVIDIA GPUs.
pub(crate) const VENDOR_NVIDIA: u32 = 0x10de;
/// `VkQueueFlags` bit for graphics queues (`VK_QUEUE_GRAPHICS_BIT`).
pub(crate) const VK_QUEUE_GRAPHICS_BIT: u32 = 0x0000_0001;
/// `VkQueueFlags` bit for compute queues (`VK_QUEUE_COMPUTE_BIT`).
pub(crate) const VK_QUEUE_COMPUTE_BIT: u32 = 0x0000_0002;
/// `VkQueueFlags` bit for transfer queues (`VK_QUEUE_TRANSFER_BIT`).
pub(crate) const VK_QUEUE_TRANSFER_BIT: u32 = 0x0000_0004;
/// `VkQueueFlags` bit for video-decode queues (`VK_QUEUE_VIDEO_DECODE_BIT_KHR`).
pub(crate) const VK_QUEUE_VIDEO_DECODE_BIT: u32 = 0x0000_0020;

/// Lightweight adapter metadata extracted from [`wgpu::AdapterInfo`] for pure selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AdapterCandidate {
    pub(crate) name: String,
    pub(crate) device_type: wgpu::DeviceType,
}

/// Optional `KOMA_HW_DECODE` environment override for Linux hardware-decode selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinuxDecodeOverride {
    Auto,
    Vulkan,
    Vaapi,
    Off,
}

/// Hardware capabilities probed from a Linux Vulkan physical device before choosing a decode backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // independent hardware capability probes from Vulkan/DRM
pub(crate) struct LinuxDecodeProbes {
    pub(crate) vendor: u32,
    pub(crate) is_cpu: bool,
    pub(crate) has_vulkan_decode_queue: bool,
    pub(crate) has_separate_compute_queue: bool,
    pub(crate) has_dmabuf_import: bool,
    pub(crate) has_render_node: bool,
}

/// Selected Linux hardware-decode backend for [`crate::HwDecodeCap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinuxDecodeChoice {
    None,
    Vulkan,
    Vaapi,
}

/// One `/dev/dri/renderD*` node's path and `(major, minor)` device numbers from `stat`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RenderNodeEntry {
    pub(crate) path: PathBuf,
    pub(crate) major: u32,
    pub(crate) minor: u32,
}

/// Candidate Vulkan queue family discovered from `vkGetPhysicalDeviceQueueFamilyProperties2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QueueFamilyCandidate {
    pub(crate) index: u32,
    pub(crate) count: u32,
    pub(crate) flags: u32,
    pub(crate) video_ops: u32,
}

/// Fixed-allocation import cache keyed by [`SurfaceId`] (`(pool_id, handle)`).
///
/// Whenever a surface arrives with a new `pool_id`, every entry from the previous decoder frame pool
/// is evicted immediately so recycled driver handles never collide and VRAM never leaks across films.
pub(crate) struct ImportCache<T> {
    active_pool: Option<u64>,
    entries: Vec<(u64, T)>,
}

impl<T> Default for ImportCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ImportCache<T> {
    /// Creates an empty cache with pre-reserved capacity for one decoder frame pool.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            active_pool: None,
            entries: Vec::with_capacity(32),
        }
    }

    /// Returns the cached entry for `id` if it belongs to the active pool.
    #[must_use]
    pub(crate) fn get(&self, id: SurfaceId) -> Option<&T> {
        if self.active_pool != Some(id.pool_id) {
            return None;
        }
        self.entries
            .iter()
            .find_map(|(handle, value)| (*handle == id.handle).then_some(value))
    }

    /// Drops every entry and forgets the pool they came from.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.active_pool = None;
    }

    /// Inserts `value` for `id`, evicting all prior entries if `id.pool_id` changed, and returns a reference to it.
    pub(crate) fn insert(&mut self, id: SurfaceId, value: T) -> &T {
        if self.active_pool != Some(id.pool_id) {
            self.entries.clear();
            self.active_pool = Some(id.pool_id);
        }
        if let Some(pos) = self
            .entries
            .iter()
            .position(|(handle, _)| *handle == id.handle)
        {
            self.entries[pos].1 = value;
            return &self.entries[pos].1;
        }
        self.entries.push((id.handle, value));
        #[allow(clippy::expect_used)] // invariant: element was just pushed above
        &self.entries.last().expect("invariant: entry pushed").1
    }

    /// Number of entries currently retained for the active pool.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Active pool identifier, if any.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn active_pool(&self) -> Option<u64> {
        self.active_pool
    }
}

/// Chooses the adapter index to open from `candidates`.
///
/// Honours a non-empty case-insensitive substring `adapter_filter` (from `WGPU_ADAPTER_NAME`), prefers
/// the first hardware (non-`Cpu`) adapter in enumeration order (preserving `DRI_PRIME` and
/// `VK_LAYER_MESA_device_select`), and falls back to `DeviceType::Cpu` (`lavapipe`, `WARP`) when no
/// hardware adapter is available.
#[must_use]
pub(crate) fn pick_adapter_index(
    candidates: &[AdapterCandidate],
    adapter_filter: Option<&str>,
) -> Option<usize> {
    let filter = adapter_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let matches = |candidate: &AdapterCandidate| match &filter {
        Some(needle) => candidate.name.to_ascii_lowercase().contains(needle),
        None => true,
    };
    let mut cpu_fallback = None;
    for (idx, candidate) in candidates.iter().enumerate() {
        if !matches(candidate) {
            continue;
        }
        if candidate.device_type != wgpu::DeviceType::Cpu {
            return Some(idx);
        }
        if cpu_fallback.is_none() {
            cpu_fallback = Some(idx);
        }
    }
    cpu_fallback
}

/// Parses the optional `KOMA_HW_DECODE` environment override (`vulkan`, `vaapi`, `off`).
#[must_use]
pub(crate) fn parse_decode_override(raw: Option<&str>) -> LinuxDecodeOverride {
    let Some(trimmed) = raw.map(str::trim) else {
        return LinuxDecodeOverride::Auto;
    };
    if trimmed.eq_ignore_ascii_case("vulkan") {
        LinuxDecodeOverride::Vulkan
    } else if trimmed.eq_ignore_ascii_case("vaapi") {
        LinuxDecodeOverride::Vaapi
    } else if trimmed.eq_ignore_ascii_case("off") {
        LinuxDecodeOverride::Off
    } else {
        LinuxDecodeOverride::Auto
    }
}

/// Selects the Linux hardware-decode backend from probed device capabilities and an optional override.
#[must_use]
pub(crate) const fn choose_linux_decode_mode(
    probes: LinuxDecodeProbes,
    override_mode: LinuxDecodeOverride,
) -> LinuxDecodeChoice {
    if probes.is_cpu {
        return LinuxDecodeChoice::None;
    }
    let can_vulkan = probes.has_vulkan_decode_queue && probes.has_separate_compute_queue;
    let can_vaapi = probes.has_dmabuf_import && probes.has_render_node;
    match override_mode {
        LinuxDecodeOverride::Off => LinuxDecodeChoice::None,
        LinuxDecodeOverride::Vulkan => {
            if can_vulkan {
                LinuxDecodeChoice::Vulkan
            } else {
                LinuxDecodeChoice::None
            }
        }
        LinuxDecodeOverride::Vaapi => {
            if can_vaapi {
                LinuxDecodeChoice::Vaapi
            } else {
                LinuxDecodeChoice::None
            }
        }
        LinuxDecodeOverride::Auto => {
            if probes.vendor == VENDOR_NVIDIA {
                if can_vulkan {
                    LinuxDecodeChoice::Vulkan
                } else {
                    LinuxDecodeChoice::None
                }
            } else if can_vaapi {
                LinuxDecodeChoice::Vaapi
            } else {
                LinuxDecodeChoice::None
            }
        }
    }
}

/// Finds the `/dev/dri/renderD*` path whose `stat` `(major, minor)` matches `VkPhysicalDeviceDrmPropertiesEXT`.
#[must_use]
pub(crate) fn match_render_node(
    entries: &[RenderNodeEntry],
    target_major: u32,
    target_minor: u32,
) -> Option<PathBuf> {
    entries
        .iter()
        .find(|entry| entry.major == target_major && entry.minor == target_minor)
        .map(|entry| entry.path.clone())
}

/// Builds the deduplicated, ordered list of Vulkan queue families to request on `vkCreateDevice` and pass to
/// FFmpeg.
///
/// `wgpu-hal` always creates its queue from `graphics_family`, and FFmpeg picks its compute, transfer and
/// video-decode queues by taking the first entry of this list that matches. FFmpeg must therefore never submit
/// to `graphics_family`: a non-graphics compute family (transfer capability synthesized when Vulkan omits the
/// optional bit; preferred without graphics) comes first, a non-graphics video-decode family follows, and
/// `graphics_family` is appended last as a sharing-only entry with `flags` and `video_ops` cleared so FFmpeg's
/// frames context can share images concurrently with the wgpu queue without selecting it for submission.
#[must_use]
pub(crate) fn select_vulkan_queues(
    graphics_family: u32,
    families: &[QueueFamilyCandidate],
) -> Vec<VulkanQueueFamily> {
    let mut selected = Vec::with_capacity(3);
    let is_compute = |family: &&QueueFamilyCandidate| {
        family.count > 0 && (family.flags & VK_QUEUE_COMPUTE_BIT) != 0
    };
    // Prefer a compute family without graphics, then any other separate compute family.
    let compute = families
        .iter()
        .filter(|family| family.index != graphics_family)
        .filter(is_compute)
        .find(|family| (family.flags & VK_QUEUE_GRAPHICS_BIT) == 0)
        .or_else(|| {
            families
                .iter()
                .filter(|family| family.index != graphics_family)
                .find(is_compute)
        });
    if let Some(comp) = compute {
        selected.push(VulkanQueueFamily {
            index: comp.index,
            count: 1,
            // Vulkan reporting of transfer capability on compute queues is optional; FFmpeg's first-match
            // transfer lookup needs the bit to avoid checking the graphics family.
            flags: comp.flags | VK_QUEUE_TRANSFER_BIT,
            video_ops: comp.video_ops,
        });
    }
    if let Some(decode) = families.iter().find(|f| {
        f.count > 0 && f.index != graphics_family && (f.flags & VK_QUEUE_VIDEO_DECODE_BIT) != 0
    }) && !selected.iter().any(|q| q.index == decode.index)
    {
        selected.push(VulkanQueueFamily {
            index: decode.index,
            count: 1,
            flags: decode.flags,
            video_ops: decode.video_ops,
        });
    }
    // Keep the wgpu family for shared-image compatibility, with no submission capability that FFmpeg can match.
    if let Some(gfx) = families
        .iter()
        .find(|f| f.index == graphics_family && f.count > 0)
    {
        selected.push(VulkanQueueFamily {
            index: gfx.index,
            count: 1,
            flags: 0,
            video_ops: 0,
        });
    }
    selected
}

/// The queue family `wgpu-hal` 30 always creates its queue from (`family_index = 0` in its `adapter.rs`).
pub(crate) const WGPU_QUEUE_FAMILY: u32 = 0;

/// Whether `selected` gives FFmpeg a video-decode family and a compute family other than `graphics_family`,
/// as `(decode, compute)`. FFmpeg and wgpu submit without a common lock, so they must not share a family.
#[must_use]
pub(crate) fn separate_queue_support(
    graphics_family: u32,
    selected: &[VulkanQueueFamily],
) -> (bool, bool) {
    let separate = |bit: u32| {
        selected
            .iter()
            .any(|q| q.index != graphics_family && (q.flags & bit) != 0)
    };
    (
        separate(VK_QUEUE_VIDEO_DECODE_BIT),
        separate(VK_QUEUE_COMPUTE_BIT),
    )
}

/// The queue families of `selected` to create beside wgpu's own `graphics_family`.
pub(crate) fn extra_queue_families(
    graphics_family: u32,
    selected: &[VulkanQueueFamily],
) -> impl Iterator<Item = u32> + '_ {
    selected
        .iter()
        .map(|q| q.index)
        .filter(move |&index| index != graphics_family)
}

/// Returns the subset of `wanted` Vulkan extensions that are advertised in `available` and not already in `existing`.
#[must_use]
pub(crate) fn filter_optional_extensions(
    available: &[&CStr],
    wanted: &[&'static CStr],
    existing: &[&'static CStr],
) -> Vec<&'static CStr> {
    wanted
        .iter()
        .copied()
        .filter(|ext| available.contains(ext) && !existing.contains(ext))
        .collect()
}

/// Subset of optional `wgpu::Features` requested by [`crate::open_device`] whenever the adapter supports them.
#[must_use]
pub(crate) fn desired_wgpu_features(available: wgpu::Features) -> wgpu::Features {
    let want = wgpu::Features::TIMESTAMP_QUERY
        .union(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
        .union(wgpu::Features::TEXTURE_FORMAT_NV12)
        .union(wgpu::Features::TEXTURE_FORMAT_P010)
        .union(wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF);
    available.intersection(want)
}

/// Validates target format and hardware surface crop bounds before touching any HAL/driver handles.
///
/// # Errors
/// Returns [`RenderError::UnsupportedFormat`] when `target_format != Rgba8Unorm`, or
/// [`RenderError::PlaneMismatch`] on plane `0` when `crop` does not fit in `coded_size`.
pub(crate) fn validate_gpu_draw_inputs(
    target_format: wgpu::TextureFormat,
    coded_size: (u32, u32),
    crop: CropRect,
) -> Result<(), RenderError> {
    if target_format != wgpu::TextureFormat::Rgba8Unorm {
        return Err(RenderError::UnsupportedFormat);
    }
    if !crop.fits_in(coded_size.0, coded_size.1) {
        return Err(RenderError::PlaneMismatch { plane: 0 });
    }
    Ok(())
}

/// Verifies that a `VulkanSurface`'s owning raw `VkDevice` matches the renderer's active `VkDevice`.
///
/// # Errors
/// Returns [`RenderError::HardwareImport`] when either handle is zero or they differ.
pub(crate) const fn vulkan_surface_matches_device(
    surface_device: u64,
    actual_device: u64,
) -> Result<(), RenderError> {
    if surface_device == 0 || surface_device != actual_device {
        return Err(RenderError::HardwareImport);
    }
    Ok(())
}

/// Single-plane `wgpu::TextureFormat` pair `(y, uv)` used when importing two-plane VA-API DMA-BUF layers.
#[must_use]
pub(crate) const fn dmabuf_plane_formats(
    format: SemiPlanarFormat,
) -> (wgpu::TextureFormat, wgpu::TextureFormat) {
    match format {
        SemiPlanarFormat::Nv12 => (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm),
        SemiPlanarFormat::P010 => (
            wgpu::TextureFormat::R16Unorm,
            wgpu::TextureFormat::Rg16Unorm,
        ),
    }
}

/// Multi-planar `wgpu::TextureFormat` used when importing a Vulkan Video `VkImage`.
#[must_use]
pub(crate) const fn vulkan_multiplanar_format(format: SemiPlanarFormat) -> wgpu::TextureFormat {
    match format {
        SemiPlanarFormat::Nv12 => wgpu::TextureFormat::NV12,
        SemiPlanarFormat::P010 => wgpu::TextureFormat::P010,
    }
}

/// Computes the next timeline semaphore signal value (`wait_value + 1`), rejecting overflow.
#[must_use]
pub(crate) const fn vulkan_signal_value(wait_value: u64) -> Option<u64> {
    wait_value.checked_add(1)
}

/// Whether `features` enables every `wgpu::Features` flag required to import a hardware surface of `format`.
#[must_use]
pub(crate) fn has_required_surface_features(
    features: wgpu::Features,
    is_dmabuf: bool,
    format: SemiPlanarFormat,
) -> bool {
    match (is_dmabuf, format) {
        (false, SemiPlanarFormat::Nv12) => features.contains(wgpu::Features::TEXTURE_FORMAT_NV12),
        (false, SemiPlanarFormat::P010) => features.contains(wgpu::Features::TEXTURE_FORMAT_P010),
        (true, SemiPlanarFormat::Nv12) => {
            features.contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF)
        }
        (true, SemiPlanarFormat::P010) => {
            features.contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF)
                && features.contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(name: &str, device_type: wgpu::DeviceType) -> AdapterCandidate {
        AdapterCandidate {
            name: name.to_owned(),
            device_type,
        }
    }

    #[test]
    fn pick_adapter_prefers_hardware_preserves_order_filters_and_falls_back_to_cpu() {
        let hybrid = [
            cand("AMD Radeon 780M Graphics", wgpu::DeviceType::IntegratedGpu),
            cand("NVIDIA GeForce RTX 4060", wgpu::DeviceType::DiscreteGpu),
            cand("llvmpipe (LLVM 19.1.1)", wgpu::DeviceType::Cpu),
        ];
        // Preserves enumeration order (DRI_PRIME / VK_LAYER_MESA_device_select).
        assert_eq!(pick_adapter_index(&hybrid, None), Some(0));
        assert_eq!(pick_adapter_index(&hybrid, Some("   ")), Some(0));
        // Case-insensitive filter selects NVIDIA or llvmpipe explicitly.
        assert_eq!(pick_adapter_index(&hybrid, Some("rtx 4060")), Some(1));
        assert_eq!(pick_adapter_index(&hybrid, Some("LLVMPIPE")), Some(2));
        assert_eq!(pick_adapter_index(&hybrid, Some("nonexistent")), None);

        // Skips CPU when a hardware GPU appears later in enumeration.
        let cpu_first = [
            cand("llvmpipe", wgpu::DeviceType::Cpu),
            cand("Intel Arc", wgpu::DeviceType::IntegratedGpu),
        ];
        assert_eq!(pick_adapter_index(&cpu_first, None), Some(1));

        // Falls back to CPU when only software adapters exist.
        let cpu_only = [
            cand("llvmpipe", wgpu::DeviceType::Cpu),
            cand("second cpu", wgpu::DeviceType::Cpu),
        ];
        assert_eq!(pick_adapter_index(&cpu_only, None), Some(0));
        assert_eq!(pick_adapter_index(&[], None), None);
    }

    #[test]
    fn parse_decode_override_handles_keywords_case_whitespace_and_unknowns() {
        assert_eq!(parse_decode_override(None), LinuxDecodeOverride::Auto);
        assert_eq!(parse_decode_override(Some("")), LinuxDecodeOverride::Auto);
        assert_eq!(
            parse_decode_override(Some("auto")),
            LinuxDecodeOverride::Auto
        );
        assert_eq!(
            parse_decode_override(Some("  VuLkAn ")),
            LinuxDecodeOverride::Vulkan
        );
        assert_eq!(
            parse_decode_override(Some("VAAPI")),
            LinuxDecodeOverride::Vaapi
        );
        assert_eq!(parse_decode_override(Some("off")), LinuxDecodeOverride::Off);
    }

    #[test]
    fn choose_linux_decode_mode_handles_vendors_overrides_and_missing_caps() {
        let nvidia = LinuxDecodeProbes {
            vendor: VENDOR_NVIDIA,
            is_cpu: false,
            has_vulkan_decode_queue: true,
            has_separate_compute_queue: true,
            has_dmabuf_import: true,
            has_render_node: true,
        };
        assert_eq!(
            choose_linux_decode_mode(nvidia, LinuxDecodeOverride::Auto),
            LinuxDecodeChoice::Vulkan
        );
        assert_eq!(
            choose_linux_decode_mode(nvidia, LinuxDecodeOverride::Vaapi),
            LinuxDecodeChoice::Vaapi
        );
        assert_eq!(
            choose_linux_decode_mode(nvidia, LinuxDecodeOverride::Off),
            LinuxDecodeChoice::None
        );
        // NVIDIA without compute or decode queue falls back to None.
        assert_eq!(
            choose_linux_decode_mode(
                LinuxDecodeProbes {
                    has_separate_compute_queue: false,
                    ..nvidia
                },
                LinuxDecodeOverride::Auto
            ),
            LinuxDecodeChoice::None
        );
        assert_eq!(
            choose_linux_decode_mode(
                LinuxDecodeProbes {
                    has_vulkan_decode_queue: false,
                    ..nvidia
                },
                LinuxDecodeOverride::Vulkan
            ),
            LinuxDecodeChoice::None
        );

        // AMD (0x1002) and Intel (0x8086) pick Vaapi in Auto, allow Vulkan override, and fall back when missing caps.
        let amd = LinuxDecodeProbes {
            vendor: 0x1002,
            ..nvidia
        };
        assert_eq!(
            choose_linux_decode_mode(amd, LinuxDecodeOverride::Auto),
            LinuxDecodeChoice::Vaapi
        );
        assert_eq!(
            choose_linux_decode_mode(amd, LinuxDecodeOverride::Vulkan),
            LinuxDecodeChoice::Vulkan
        );
        assert_eq!(
            choose_linux_decode_mode(
                LinuxDecodeProbes {
                    has_render_node: false,
                    ..amd
                },
                LinuxDecodeOverride::Auto
            ),
            LinuxDecodeChoice::None
        );
        assert_eq!(
            choose_linux_decode_mode(
                LinuxDecodeProbes {
                    has_dmabuf_import: false,
                    ..amd
                },
                LinuxDecodeOverride::Vaapi
            ),
            LinuxDecodeChoice::None
        );

        // Software GPU always returns None regardless of override.
        assert_eq!(
            choose_linux_decode_mode(
                LinuxDecodeProbes {
                    is_cpu: true,
                    ..nvidia
                },
                LinuxDecodeOverride::Vulkan
            ),
            LinuxDecodeChoice::None
        );
    }

    #[test]
    fn match_render_node_finds_exact_major_minor_across_hybrid_laptop_nodes() {
        let nodes = [
            RenderNodeEntry {
                path: PathBuf::from("/dev/dri/renderD128"),
                major: 226,
                minor: 128,
            },
            RenderNodeEntry {
                path: PathBuf::from("/dev/dri/renderD129"),
                major: 226,
                minor: 129,
            },
        ];
        assert_eq!(
            match_render_node(&nodes, 226, 129),
            Some(PathBuf::from("/dev/dri/renderD129"))
        );
        assert_eq!(match_render_node(&nodes, 226, 130), None);
        assert_eq!(match_render_node(&nodes, 227, 129), None);
    }

    #[test]
    fn a_cleared_import_cache_holds_nothing_and_no_pool() {
        let mut cache = ImportCache::<u32>::default();
        let a = SurfaceId {
            pool_id: 1,
            handle: 10,
        };
        cache.insert(a, 100);
        cache.clear();
        assert_eq!(cache.get(a), None);
        assert_eq!((cache.len(), cache.active_pool()), (0, None));
        // The same pool is taken up again.
        assert_eq!(*cache.insert(a, 101), 101);
        assert_eq!((cache.len(), cache.active_pool()), (1, Some(1)));
    }

    #[test]
    fn import_cache_reuses_within_pool_and_evicts_on_pool_change() {
        let mut cache = ImportCache::<u32>::default();
        let a = SurfaceId {
            pool_id: 1,
            handle: 10,
        };
        let b = SurfaceId {
            pool_id: 1,
            handle: 20,
        };
        assert_eq!(cache.get(a), None);
        assert_eq!(cache.active_pool(), None);

        assert_eq!(*cache.insert(a, 100), 100);
        assert_eq!(*cache.insert(b, 200), 200);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.active_pool(), Some(1));
        assert_eq!(cache.get(a), Some(&100));
        assert_eq!(cache.get(b), Some(&200));

        // Overwriting an existing handle updates in place without growing.
        assert_eq!(*cache.insert(a, 101), 101);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(a), Some(&101));

        // Recycled handle `10` in a new pool_id (`2`) misses and evicts pool `1`.
        let recycled = SurfaceId {
            pool_id: 2,
            handle: 10,
        };
        assert_eq!(cache.get(recycled), None);
        assert_eq!(*cache.insert(recycled, 999), 999);
        assert_eq!(cache.active_pool(), Some(2));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(a), None);
        assert_eq!(cache.get(b), None);
        assert_eq!(cache.get(recycled), Some(&999));
    }

    #[test]
    fn select_vulkan_queues_orders_dedicated_compute_decode_then_graphics_without_duplicates() {
        let families = [
            QueueFamilyCandidate {
                index: 0,
                count: 16,
                flags: VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT,
                video_ops: 0,
            },
            // Shared graphics+compute family before the dedicated compute family must lose to dedicated compute.
            QueueFamilyCandidate {
                index: 1,
                count: 2,
                flags: VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT,
                video_ops: 0,
            },
            // Zero-flag non-graphics family must not match dedicated compute.
            QueueFamilyCandidate {
                index: 2,
                count: 2,
                flags: 0,
                video_ops: 0,
            },
            // Zero-count dedicated compute family must be skipped.
            QueueFamilyCandidate {
                index: 3,
                count: 0,
                flags: VK_QUEUE_COMPUTE_BIT,
                video_ops: 0,
            },
            QueueFamilyCandidate {
                index: 4,
                count: 8,
                flags: VK_QUEUE_COMPUTE_BIT | VK_QUEUE_TRANSFER_BIT,
                video_ops: 0,
            },
            // Zero-count video decode family must be skipped in favour of the live one.
            QueueFamilyCandidate {
                index: 5,
                count: 0,
                flags: VK_QUEUE_VIDEO_DECODE_BIT,
                video_ops: 0x0f,
            },
            QueueFamilyCandidate {
                index: 6,
                count: 1,
                flags: VK_QUEUE_VIDEO_DECODE_BIT,
                video_ops: 0x0f,
            },
        ];
        let picked = select_vulkan_queues(0, &families);
        assert_eq!(
            picked,
            vec![
                VulkanQueueFamily {
                    index: 4,
                    count: 1,
                    flags: VK_QUEUE_COMPUTE_BIT | VK_QUEUE_TRANSFER_BIT,
                    video_ops: 0,
                },
                VulkanQueueFamily {
                    index: 6,
                    count: 1,
                    flags: VK_QUEUE_VIDEO_DECODE_BIT,
                    video_ops: 0x0f,
                },
                VulkanQueueFamily {
                    index: 0,
                    count: 1,
                    flags: 0,
                    video_ops: 0,
                },
            ]
        );
    }

    #[test]
    fn select_vulkan_queues_falls_back_to_a_separate_compute_family_and_skips_empty() {
        let shared = [
            QueueFamilyCandidate {
                index: 0,
                count: 1,
                flags: VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_VIDEO_DECODE_BIT,
                video_ops: 0x03,
            },
            QueueFamilyCandidate {
                index: 1,
                count: 0,
                flags: VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT,
                video_ops: 0,
            },
            QueueFamilyCandidate {
                index: 2,
                count: 1,
                flags: VK_QUEUE_GRAPHICS_BIT,
                video_ops: 0,
            },
            QueueFamilyCandidate {
                index: 3,
                count: 1,
                flags: VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT,
                video_ops: 0,
            },
        ];
        let picked_shared = select_vulkan_queues(0, &shared);
        assert_eq!(picked_shared.len(), 2);
        assert_eq!(picked_shared[0].index, 3);
        assert_eq!(
            picked_shared[0].flags,
            VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT | VK_QUEUE_TRANSFER_BIT
        );
        assert_eq!(picked_shared[1].index, 0);
        assert_eq!((picked_shared[1].flags, picked_shared[1].video_ops), (0, 0));

        // When only graphics_family has COMPUTE, it is kept as a sharing-only entry with no submission flags.
        let gfx_only = [
            QueueFamilyCandidate {
                index: 0,
                count: 1,
                flags: VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT,
                video_ops: 0,
            },
            QueueFamilyCandidate {
                index: 1,
                count: 1,
                flags: VK_QUEUE_GRAPHICS_BIT,
                video_ops: 0,
            },
        ];
        let picked_gfx_only = select_vulkan_queues(0, &gfx_only);
        assert_eq!(picked_gfx_only.len(), 1);
        assert_eq!(picked_gfx_only[0].index, 0);
        assert_eq!(
            (picked_gfx_only[0].flags, picked_gfx_only[0].video_ops),
            (0, 0)
        );

        // Zero-count graphics family yields empty when no other families qualify.
        let empty = [QueueFamilyCandidate {
            index: 0,
            count: 0,
            flags: VK_QUEUE_GRAPHICS_BIT,
            video_ops: 0,
        }];
        assert!(select_vulkan_queues(0, &empty).is_empty());
    }

    #[test]
    fn select_vulkan_queues_keeps_a_compute_decode_family_once() {
        let families = [
            QueueFamilyCandidate {
                index: 0,
                count: 1,
                flags: VK_QUEUE_GRAPHICS_BIT,
                video_ops: 0,
            },
            QueueFamilyCandidate {
                index: 1,
                count: 1,
                flags: VK_QUEUE_COMPUTE_BIT | VK_QUEUE_VIDEO_DECODE_BIT,
                video_ops: 0x0f,
            },
        ];
        let picked = select_vulkan_queues(0, &families);
        assert_eq!(
            picked,
            vec![
                VulkanQueueFamily {
                    index: 1,
                    count: 1,
                    flags: VK_QUEUE_COMPUTE_BIT | VK_QUEUE_VIDEO_DECODE_BIT | VK_QUEUE_TRANSFER_BIT,
                    video_ops: 0x0f,
                },
                VulkanQueueFamily {
                    index: 0,
                    count: 1,
                    flags: 0,
                    video_ops: 0,
                },
            ]
        );
    }

    #[test]
    fn select_vulkan_queues_never_selects_wgpu_family_for_decode_or_submission() {
        let families = [
            QueueFamilyCandidate {
                index: 0,
                count: 1,
                flags: VK_QUEUE_GRAPHICS_BIT
                    | VK_QUEUE_COMPUTE_BIT
                    | VK_QUEUE_TRANSFER_BIT
                    | VK_QUEUE_VIDEO_DECODE_BIT,
                video_ops: 0x0f,
            },
            QueueFamilyCandidate {
                index: 3,
                count: 1,
                flags: VK_QUEUE_VIDEO_DECODE_BIT,
                video_ops: 0x0f,
            },
        ];
        let picked = select_vulkan_queues(0, &families);
        assert_eq!(
            picked,
            vec![
                VulkanQueueFamily {
                    index: 3,
                    count: 1,
                    flags: VK_QUEUE_VIDEO_DECODE_BIT,
                    video_ops: 0x0f,
                },
                VulkanQueueFamily {
                    index: 0,
                    count: 1,
                    flags: 0,
                    video_ops: 0,
                },
            ]
        );
    }

    #[test]
    fn select_vulkan_queues_does_not_offer_decode_on_the_wgpu_family() {
        let families = [
            QueueFamilyCandidate {
                index: 0,
                count: 1,
                flags: VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_VIDEO_DECODE_BIT,
                video_ops: 0x0f,
            },
            QueueFamilyCandidate {
                index: 2,
                count: 1,
                flags: VK_QUEUE_COMPUTE_BIT,
                video_ops: 0,
            },
        ];
        let picked = select_vulkan_queues(0, &families);
        assert_eq!(
            picked,
            vec![
                VulkanQueueFamily {
                    index: 2,
                    count: 1,
                    flags: VK_QUEUE_COMPUTE_BIT | VK_QUEUE_TRANSFER_BIT,
                    video_ops: 0,
                },
                VulkanQueueFamily {
                    index: 0,
                    count: 1,
                    flags: 0,
                    video_ops: 0,
                },
            ]
        );
        assert!(
            picked
                .iter()
                .all(|q| (q.flags & VK_QUEUE_VIDEO_DECODE_BIT) == 0),
            "decode on the wgpu family must not be offered to FFmpeg"
        );
    }

    #[test]
    fn filter_optional_extensions_and_helpers_cover_all_variants() {
        let avail = [c"VK_KHR_video_queue", c"VK_EXT_queue_family_foreign"];
        let wanted = [
            c"VK_KHR_video_queue",
            c"VK_KHR_video_decode_queue",
            c"VK_EXT_queue_family_foreign",
        ];
        let existing = [c"VK_KHR_video_queue"];
        assert_eq!(
            filter_optional_extensions(&avail, &wanted, &existing),
            vec![c"VK_EXT_queue_family_foreign"]
        );

        let all = wgpu::Features::TIMESTAMP_QUERY
            | wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
            | wgpu::Features::TEXTURE_FORMAT_NV12
            | wgpu::Features::TEXTURE_FORMAT_P010
            | wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF
            | wgpu::Features::DEPTH_CLIP_CONTROL;
        let selected = desired_wgpu_features(all);
        assert!(selected.contains(wgpu::Features::TIMESTAMP_QUERY));
        assert!(selected.contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM));
        assert!(selected.contains(wgpu::Features::TEXTURE_FORMAT_NV12));
        assert!(selected.contains(wgpu::Features::TEXTURE_FORMAT_P010));
        assert!(selected.contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF));
        assert!(!selected.contains(wgpu::Features::DEPTH_CLIP_CONTROL));

        assert_eq!(
            validate_gpu_draw_inputs(
                wgpu::TextureFormat::Rgba8Unorm,
                (1920, 1088),
                CropRect::full(1920, 1080)
            ),
            Ok(())
        );
        assert_eq!(
            validate_gpu_draw_inputs(
                wgpu::TextureFormat::Rgba16Float,
                (1920, 1088),
                CropRect::full(1920, 1080)
            ),
            Err(RenderError::UnsupportedFormat)
        );
        assert_eq!(
            validate_gpu_draw_inputs(
                wgpu::TextureFormat::Rgba8Unorm,
                (1920, 1080),
                CropRect::full(1920, 1088)
            ),
            Err(RenderError::PlaneMismatch { plane: 0 })
        );

        assert_eq!(vulkan_surface_matches_device(42, 42), Ok(()));
        assert_eq!(
            vulkan_surface_matches_device(0, 0),
            Err(RenderError::HardwareImport)
        );
        assert_eq!(
            vulkan_surface_matches_device(42, 43),
            Err(RenderError::HardwareImport)
        );

        assert_eq!(
            dmabuf_plane_formats(SemiPlanarFormat::Nv12),
            (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)
        );
        assert_eq!(
            dmabuf_plane_formats(SemiPlanarFormat::P010),
            (
                wgpu::TextureFormat::R16Unorm,
                wgpu::TextureFormat::Rg16Unorm
            )
        );
        assert_eq!(
            vulkan_multiplanar_format(SemiPlanarFormat::Nv12),
            wgpu::TextureFormat::NV12
        );
        assert_eq!(
            vulkan_multiplanar_format(SemiPlanarFormat::P010),
            wgpu::TextureFormat::P010
        );
        assert_eq!(vulkan_signal_value(0), Some(1));
        assert_eq!(vulkan_signal_value(u64::MAX), None);
    }

    #[test]
    fn has_required_surface_features_checks_vulkan_and_dmabuf_format_flags() {
        assert!(has_required_surface_features(
            wgpu::Features::TEXTURE_FORMAT_NV12,
            false,
            SemiPlanarFormat::Nv12
        ));
        assert!(!has_required_surface_features(
            wgpu::Features::TEXTURE_FORMAT_P010,
            false,
            SemiPlanarFormat::Nv12
        ));
        assert!(has_required_surface_features(
            wgpu::Features::TEXTURE_FORMAT_P010,
            false,
            SemiPlanarFormat::P010
        ));
        assert!(!has_required_surface_features(
            wgpu::Features::TEXTURE_FORMAT_NV12,
            false,
            SemiPlanarFormat::P010
        ));
        assert!(has_required_surface_features(
            wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF,
            true,
            SemiPlanarFormat::Nv12
        ));
        assert!(!has_required_surface_features(
            wgpu::Features::TEXTURE_FORMAT_16BIT_NORM,
            true,
            SemiPlanarFormat::Nv12
        ));
        assert!(has_required_surface_features(
            wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF
                .union(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM),
            true,
            SemiPlanarFormat::P010
        ));
        assert!(!has_required_surface_features(
            wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF,
            true,
            SemiPlanarFormat::P010
        ));
        assert!(!has_required_surface_features(
            wgpu::Features::TEXTURE_FORMAT_16BIT_NORM,
            true,
            SemiPlanarFormat::P010
        ));
    }

    #[test]
    fn separate_queue_support_ignores_the_wgpu_family() {
        let family = |index, flags| VulkanQueueFamily {
            index,
            count: 1,
            flags,
            video_ops: 0,
        };
        let all = VK_QUEUE_COMPUTE_BIT | VK_QUEUE_VIDEO_DECODE_BIT;
        // Only wgpu's family can decode and compute: nothing is separate.
        assert_eq!(
            separate_queue_support(WGPU_QUEUE_FAMILY, &[family(WGPU_QUEUE_FAMILY, all)]),
            (false, false)
        );
        assert_eq!(
            separate_queue_support(WGPU_QUEUE_FAMILY, &[family(2, VK_QUEUE_VIDEO_DECODE_BIT)]),
            (true, false)
        );
        assert_eq!(
            separate_queue_support(WGPU_QUEUE_FAMILY, &[family(1, VK_QUEUE_COMPUTE_BIT)]),
            (false, true)
        );
        assert_eq!(
            separate_queue_support(3, &[family(3, all), family(0, all)]),
            (true, true)
        );
        assert_eq!(
            separate_queue_support(WGPU_QUEUE_FAMILY, &[]),
            (false, false)
        );
    }

    #[test]
    fn extra_queue_families_leave_out_the_wgpu_family() {
        let family = |index| VulkanQueueFamily {
            index,
            count: 1,
            flags: 0,
            video_ops: 0,
        };
        let selected = [family(1), family(2), family(WGPU_QUEUE_FAMILY)];
        assert_eq!(
            extra_queue_families(WGPU_QUEUE_FAMILY, &selected).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(
            extra_queue_families(2, &selected).collect::<Vec<_>>(),
            [1, 0]
        );
    }
}
