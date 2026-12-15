//! Pure hardware-decoding decisions and descriptors for `koma-ffmpeg`, kept out of `ffi::hw_shim`
//! so every branch is tested and mutation-checked on all three CI operating systems.

// In step 5b the FFI callers of several pure helpers live under `#[cfg(target_os = "linux")]` in
// `ffi::hw_shim`; keeping these items compiled unconditionally ensures Windows and macOS CI run their
// unit and mutation tests.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::ffi::{CStr, c_int};
use std::sync::atomic::{AtomicU64, Ordering};

use ffmpeg_sys_next as sys;
use koma_core::PixelFormat;
use koma_core::hw::{CropRect, SemiPlanarFormat};

use crate::formats::pixel_format;

const CODEC_H264: u32 = sys::AVCodecID::AV_CODEC_ID_H264 as u32;
const CODEC_HEVC: u32 = sys::AVCodecID::AV_CODEC_ID_HEVC as u32;
const CODEC_VP9: u32 = sys::AVCodecID::AV_CODEC_ID_VP9 as u32;
const CODEC_AV1: u32 = sys::AVCodecID::AV_CODEC_ID_AV1 as u32;
const CODEC_MPEG2: u32 = sys::AVCodecID::AV_CODEC_ID_MPEG2VIDEO as u32;
const CODEC_VC1: u32 = sys::AVCodecID::AV_CODEC_ID_VC1 as u32;

const PIX_NONE: i32 = sys::AVPixelFormat::AV_PIX_FMT_NONE as i32;
const PIX_YUV420P: i32 = sys::AVPixelFormat::AV_PIX_FMT_YUV420P as i32;
const PIX_YUVJ420P: i32 = sys::AVPixelFormat::AV_PIX_FMT_YUVJ420P as i32;
const PIX_YUV420P10LE: i32 = sys::AVPixelFormat::AV_PIX_FMT_YUV420P10LE as i32;
const PIX_NV12: i32 = sys::AVPixelFormat::AV_PIX_FMT_NV12 as i32;
const PIX_P010LE: i32 = sys::AVPixelFormat::AV_PIX_FMT_P010LE as i32;

const AGAIN: c_int = sys::AVERROR(sys::EAGAIN);

/// `VK_IMAGE_USAGE_STORAGE_BIT` (`vulkan_core.h`, Vulkan 1.4.341).
const VK_IMAGE_USAGE_STORAGE_BIT: u32 = 0x0000_0008;
/// `VK_IMAGE_USAGE_VIDEO_ENCODE_SRC_BIT_KHR` (`vulkan_core.h`, Vulkan 1.4.341).
const VK_IMAGE_USAGE_VIDEO_ENCODE_SRC_BIT_KHR: u32 = 0x0000_4000;
/// `VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT` (`0x0000_0008`) plus `VK_IMAGE_CREATE_EXTENDED_USAGE_BIT`
/// (`0x0000_0100`, `vulkan_core.h`, Vulkan 1.4.341), without `VK_IMAGE_CREATE_ALIAS_BIT` (`0x0000_0400`).
const VK_FRAMES_IMG_FLAGS: u32 = 0x0000_0108;

/// DRM fourcc `R8  ` (8-bit single-channel luma plane).
pub(crate) const DRM_FORMAT_R8: u32 = u32::from_le_bytes(*b"R8  ");
/// DRM fourcc `GR88` (8-bit two-channel interleaved chroma plane).
pub(crate) const DRM_FORMAT_GR88: u32 = u32::from_le_bytes(*b"GR88");
/// DRM fourcc `R16 ` (16-bit single-channel luma plane, upper 10 bits for P010).
pub(crate) const DRM_FORMAT_R16: u32 = u32::from_le_bytes(*b"R16 ");
/// DRM fourcc `GR32` (`DRM_FORMAT_GR1616`, 16-bit two-channel interleaved chroma plane).
pub(crate) const DRM_FORMAT_GR1616: u32 = u32::from_le_bytes(*b"GR32");
/// DRM fourcc `NV12` (multi-plane 8-bit 4:2:0 semi-planar YUV).
pub(crate) const DRM_FORMAT_NV12: u32 = u32::from_le_bytes(*b"NV12");
/// DRM fourcc `P010` (multi-plane 10-bit 4:2:0 semi-planar YUV).
pub(crate) const DRM_FORMAT_P010: u32 = u32::from_le_bytes(*b"P010");

/// Monotonic pool identifier generator shared across every `VideoDecoder` in the process.
static NEXT_POOL_ID: AtomicU64 = AtomicU64::new(1);

/// Which hardware decoding backend a [`crate::HardwareDevice`] wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HwKind {
    /// Vulkan Video sharing `koma-render`'s `VkDevice`.
    Vulkan,
    /// Linux VA-API on a DRM render node.
    Vaapi,
}

/// Decision made before opening a video decoder: whether to configure hardware acceleration and whether
/// to select a named decoder (`"av1"` for hardware AV1; `None` for FFmpeg's default decoder).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HwPlan {
    /// Whether hardware acceleration should be configured on the decoder context.
    pub(crate) use_hw: bool,
    /// Explicit decoder name (`avcodec_find_decoder_by_name`) when needed, else `None`.
    pub(crate) decoder_name: Option<&'static CStr>,
}

/// Decides whether hardware decoding should be attempted for a video stream.
///
/// Hardware decoding is enabled only when a hardware device is supplied, the codec has a hwaccel on that
/// backend (H.264, HEVC, VP9 and AV1 on Vulkan and VA-API; MPEG-2 and VC-1 on VA-API), and the probed
/// pixel format is either unknown (`AV_PIX_FMT_NONE`) or 8-/10-bit 4:2:0 (`YUV420P`, `YUVJ420P`,
/// `YUV420P10LE`). Hardware AV1 selects FFmpeg's native `"av1"` decoder because `avcodec_find_decoder`
/// prefers `libdav1d`, which has no hwaccel hooks.
pub(crate) fn hw_decode_plan(
    codec_id: u32,
    probed_pix_fmt: i32,
    hw_kind: Option<HwKind>,
) -> HwPlan {
    let Some(kind) = hw_kind else {
        return HwPlan {
            use_hw: false,
            decoder_name: None,
        };
    };

    let codec_supported = match kind {
        HwKind::Vulkan => matches!(codec_id, CODEC_H264 | CODEC_HEVC | CODEC_VP9 | CODEC_AV1),
        HwKind::Vaapi => matches!(
            codec_id,
            CODEC_H264 | CODEC_HEVC | CODEC_VP9 | CODEC_AV1 | CODEC_MPEG2 | CODEC_VC1
        ),
    };
    let format_supported = matches!(
        probed_pix_fmt,
        PIX_NONE | PIX_YUV420P | PIX_YUVJ420P | PIX_YUV420P10LE
    );

    if codec_supported && format_supported {
        HwPlan {
            use_hw: true,
            decoder_name: (codec_id == CODEC_AV1).then_some(c"av1"),
        }
    } else {
        HwPlan {
            use_hw: false,
            decoder_name: None,
        }
    }
}

/// Computes the visible [`CropRect`] inside coded dimensions `(coded_w, coded_h)` from FFmpeg's
/// hardware `AVFrame` fields (`width`, `height`, `crop_left`, `crop_top`).
///
/// On hardware frames (`AV_PIX_FMT_FLAG_HWACCEL`), FFmpeg's `av_frame_apply_cropping` subtracts
/// `crop_right` and `crop_bottom` from `width`/`height` but leaves `crop_left`/`crop_top` unapplied
/// (`libavutil/frame.c`, lines 786 to 791, FFmpeg 9.1). Returns `None` on negative, zero, overflowing,
/// or out-of-bounds values.
pub(crate) fn crop_from_raw(
    coded_w: i32,
    coded_h: i32,
    frame_w: i32,
    frame_h: i32,
    crop_left: usize,
    crop_top: usize,
) -> Option<CropRect> {
    let coded_w = u32::try_from(coded_w).ok()?;
    let coded_h = u32::try_from(coded_h).ok()?;
    let frame_w = u32::try_from(frame_w).ok()?;
    let frame_h = u32::try_from(frame_h).ok()?;
    let left = u32::try_from(crop_left).ok()?;
    let top = u32::try_from(crop_top).ok()?;
    let width = frame_w.checked_sub(left)?;
    let height = frame_h.checked_sub(top)?;
    let crop = CropRect {
        left,
        top,
        width,
        height,
    };
    crop.fits_in(coded_w, coded_h).then_some(crop)
}

/// Maps an `AVHWFramesContext::sw_format` value to a [`SemiPlanarFormat`].
pub(crate) fn semi_planar_from_sw_format(raw_pix_fmt: i32) -> Option<SemiPlanarFormat> {
    match raw_pix_fmt {
        PIX_NV12 => Some(SemiPlanarFormat::Nv12),
        PIX_P010LE => Some(SemiPlanarFormat::P010),
        _ => None,
    }
}

/// Plain-value mirror of `AVDRMObjectDescriptor` for pure validation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawDrmObject {
    /// File descriptor (`< 0` is invalid).
    pub(crate) fd: i32,
    /// Backing object size in bytes (`0` is invalid).
    pub(crate) size: u64,
    /// DRM format modifier.
    pub(crate) modifier: u64,
}

/// Plain-value mirror of `AVDRMPlaneDescriptor` for pure validation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawDrmPlane {
    /// Index into the objects slice.
    pub(crate) object_index: i32,
    /// Byte offset inside the object.
    pub(crate) offset: isize,
    /// Row stride in bytes.
    pub(crate) pitch: isize,
}

/// Plain-value mirror of `AVDRMLayerDescriptor` for pure validation (fixed capacity, zero allocation).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RawDrmLayer {
    /// DRM fourcc code of this layer.
    pub(crate) format: u32,
    /// Valid entries in `planes` (`0..=4`).
    pub(crate) nb_planes: usize,
    /// Plane descriptors.
    pub(crate) planes: [RawDrmPlane; 4],
}

/// Validated layer fields ready to wrap in [`koma_core::hw::DmaBufLayer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DrmLayerSpec {
    /// Valid non-negative file descriptor.
    pub(crate) fd: i32,
    /// DRM fourcc format code.
    pub(crate) drm_fourcc: u32,
    /// DRM format modifier.
    pub(crate) modifier: u64,
    /// Byte offset inside the DMA-BUF object.
    pub(crate) offset: u64,
    /// Positive row stride in bytes.
    pub(crate) pitch: u32,
    /// Positive DMA-BUF object size in bytes.
    pub(crate) object_size: u64,
}

/// Resolves one plane descriptor against `objects`, rejecting bad indices, negative fds, non-positive
/// pitches or zero-sized objects.
fn resolve_drm_plane(
    objects: &[RawDrmObject],
    fourcc: u32,
    plane: RawDrmPlane,
) -> Option<DrmLayerSpec> {
    let index = usize::try_from(plane.object_index).ok()?;
    let object = objects.get(index)?;
    if object.fd < 0 || object.size == 0 {
        return None;
    }
    let offset = u64::try_from(plane.offset).ok()?;
    let pitch = u32::try_from(plane.pitch).ok().filter(|&p| p > 0)?;
    Some(DrmLayerSpec {
        fd: object.fd,
        drm_fourcc: fourcc,
        modifier: object.modifier,
        offset,
        pitch,
        object_size: object.size,
    })
}

/// Maps a DRM PRIME descriptor's objects and layers into a validated `(SemiPlanarFormat, [DrmLayerSpec; 2])`.
///
/// Accepts both separate-layer exports (`[R8, GR88]` for NV12, `[R16, GR32]` for P010) and single
/// two-plane layer exports (`[NV12]` or `[P010]`). Returns `None` on any unknown format, unexpected
/// layer/plane count, out-of-range object index, negative fd, negative offset, or non-positive pitch/size.
pub(crate) fn map_drm_layers(
    objects: &[RawDrmObject],
    layers: &[RawDrmLayer],
) -> Option<(SemiPlanarFormat, [DrmLayerSpec; 2])> {
    match layers {
        [y_layer, uv_layer] if y_layer.nb_planes == 1 && uv_layer.nb_planes == 1 => {
            let format = match (y_layer.format, uv_layer.format) {
                (DRM_FORMAT_R8, DRM_FORMAT_GR88) => SemiPlanarFormat::Nv12,
                (DRM_FORMAT_R16, DRM_FORMAT_GR1616) => SemiPlanarFormat::P010,
                _ => return None,
            };
            let y = resolve_drm_plane(objects, y_layer.format, y_layer.planes[0])?;
            let uv = resolve_drm_plane(objects, uv_layer.format, uv_layer.planes[0])?;
            Some((format, [y, uv]))
        }
        [layer] if layer.nb_planes == 2 => {
            let format = match layer.format {
                DRM_FORMAT_NV12 => SemiPlanarFormat::Nv12,
                DRM_FORMAT_P010 => SemiPlanarFormat::P010,
                _ => return None,
            };
            let y = resolve_drm_plane(objects, layer.format, layer.planes[0])?;
            let uv = resolve_drm_plane(objects, layer.format, layer.planes[1])?;
            Some((format, [y, uv]))
        }
        _ => None,
    }
}

/// Picks `wanted` from FFmpeg's `get_format` list when offered.
pub(crate) fn choose_hw_format(offered: &[i32], wanted: i32) -> Option<i32> {
    offered.contains(&wanted).then_some(wanted)
}

/// Picks the first software pixel format Koma uploads from FFmpeg's `get_format` list, or `AV_PIX_FMT_NONE`
/// when none is offered (for example FFmpeg's native `"av1"` decoder without hwaccel).
pub(crate) fn choose_fallback_sw_format(offered: &[i32]) -> i32 {
    offered
        .iter()
        .copied()
        .find(|&fmt| pixel_format(fmt) != PixelFormat::Other)
        .unwrap_or(PIX_NONE)
}

/// Strips `VK_IMAGE_USAGE_STORAGE_BIT` and `VK_IMAGE_USAGE_VIDEO_ENCODE_SRC_BIT_KHR` from FFmpeg's
/// default Vulkan frame usage mask so decoded images are valid for `wgpu` sampling without storage/encode
/// capability conflicts.
pub(crate) fn vulkan_frames_usage(usage: u32) -> u32 {
    (usage & !VK_IMAGE_USAGE_STORAGE_BIT) & !VK_IMAGE_USAGE_VIDEO_ENCODE_SRC_BIT_KHR
}

/// `VkImageCreateFlags` for Vulkan Video output images: mutable format plus extended usage, without
/// `VK_IMAGE_CREATE_ALIAS_BIT` (which fails NVIDIA validation `VUID-06811`).
pub(crate) const fn vulkan_frames_img_flags() -> u32 {
    VK_FRAMES_IMG_FLAGS
}

/// Maps `skip_non_ref` to FFmpeg's `AVCodecContext.skip_frame` value.
pub(crate) const fn skip_frame_value(skip_non_ref: bool) -> sys::AVDiscard {
    if skip_non_ref {
        sys::AVDiscard::AVDISCARD_NONREF
    } else {
        sys::AVDiscard::AVDISCARD_DEFAULT
    }
}

/// Clamps `extra_hw_frames` to `c_int::MAX` for `AVCodecContext.extra_hw_frames`.
pub(crate) fn extra_hw_frames_cint(extra: u32) -> c_int {
    c_int::try_from(extra).unwrap_or(c_int::MAX)
}

/// Whether a failed `send_packet` on a hardware decoder should transparently swap to the saved software
/// fallback and replay the packet.
///
/// Triggers only before the first frame has been emitted, while a hardware decoder is active and a
/// fallback exists, and only on real errors (never `0`, `AVERROR(EAGAIN)` or `AVERROR_EOF`).
pub(crate) fn should_retry_software(
    hw_active: bool,
    emitted_frame: bool,
    has_fallback: bool,
    code: c_int,
) -> bool {
    hw_active
        && !emitted_frame
        && has_fallback
        && code < 0
        && code != AGAIN
        && code != sys::AVERROR_EOF
}

/// Allocates a fresh non-zero monotonic pool identifier for a newly created hardware frame pool.
pub(crate) fn next_pool_id() -> u64 {
    NEXT_POOL_ID.fetch_add(1, Ordering::Relaxed)
}

/// Fixed-size, allocation-free tracker mapping a decoder's live `AVHWFramesContext` pointers to unique
/// process-wide `pool_id`s across mid-stream format changes and address reuse.
#[derive(Debug, Default)]
pub(crate) struct PoolTracker {
    entries: [(usize, u64); 4],
    last_seq: u64,
    next_slot: usize,
}

impl PoolTracker {
    /// Resolves the `pool_id` for a frame whose `AVHWFramesContext` lives at `frame_frames_ptr`, given
    /// the decoder context's current `avctx_frames_ptr` and `get_format` sequence number `format_seq`.
    ///
    /// Returns `0` when `frame_frames_ptr == 0` (software frame). When `format_seq` advances, the
    /// decoder's current pool `avctx_frames_ptr` receives a fresh `pool_id`, replacing any dead entry
    /// at that address while preserving live entries for earlier pools still draining from reorder
    /// buffers.
    pub(crate) fn resolve(
        &mut self,
        avctx_frames_ptr: usize,
        format_seq: u64,
        frame_frames_ptr: usize,
    ) -> u64 {
        if frame_frames_ptr == 0 {
            return 0;
        }
        if format_seq != self.last_seq && avctx_frames_ptr != 0 {
            self.last_seq = format_seq;
            self.insert_fresh(avctx_frames_ptr);
        }
        if let Some(&(_, id)) = self
            .entries
            .iter()
            .find(|&&(ptr, id)| ptr == frame_frames_ptr && id != 0)
        {
            return id;
        }
        self.insert_fresh(frame_frames_ptr)
    }

    fn insert_fresh(&mut self, ptr: usize) -> u64 {
        let id = next_pool_id();
        if let Some(slot) = self.entries.iter_mut().find(|entry| entry.0 == ptr) {
            slot.1 = id;
            return id;
        }
        let index = self.next_slot;
        self.entries[index] = (ptr, id);
        self.next_slot = (index + 1) % self.entries.len();
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIX_YUV422P: i32 = sys::AVPixelFormat::AV_PIX_FMT_YUV422P as i32;
    const PIX_YUV444P: i32 = sys::AVPixelFormat::AV_PIX_FMT_YUV444P as i32;
    const PIX_YUV420P12LE: i32 = sys::AVPixelFormat::AV_PIX_FMT_YUV420P12LE as i32;
    const PIX_RGB24: i32 = sys::AVPixelFormat::AV_PIX_FMT_RGB24 as i32;
    const CODEC_PNG: u32 = sys::AVCodecID::AV_CODEC_ID_PNG as u32;

    #[test]
    fn hw_decode_plan_gates_by_device_codec_and_pixel_format() {
        let off = HwPlan {
            use_hw: false,
            decoder_name: None,
        };
        let hw_default = HwPlan {
            use_hw: true,
            decoder_name: None,
        };
        let hw_av1 = HwPlan {
            use_hw: true,
            decoder_name: Some(c"av1"),
        };

        // No hardware device -> always software.
        assert_eq!(hw_decode_plan(CODEC_H264, PIX_YUV420P, None), off);
        assert_eq!(hw_decode_plan(CODEC_AV1, PIX_YUV420P, None), off);

        // Supported codecs on both Vulkan and VA-API across every accepted probed pixel format.
        for kind in [HwKind::Vulkan, HwKind::Vaapi] {
            for pix in [PIX_NONE, PIX_YUV420P, PIX_YUVJ420P, PIX_YUV420P10LE] {
                assert_eq!(hw_decode_plan(CODEC_H264, pix, Some(kind)), hw_default);
                assert_eq!(hw_decode_plan(CODEC_HEVC, pix, Some(kind)), hw_default);
                assert_eq!(hw_decode_plan(CODEC_VP9, pix, Some(kind)), hw_default);
                assert_eq!(hw_decode_plan(CODEC_AV1, pix, Some(kind)), hw_av1);
            }
            // Unsupported pixel formats (12-bit, 4:2:2, 4:4:4, RGB) stay in software.
            for pix in [PIX_YUV420P12LE, PIX_YUV422P, PIX_YUV444P, PIX_RGB24] {
                assert_eq!(hw_decode_plan(CODEC_HEVC, pix, Some(kind)), off);
                assert_eq!(hw_decode_plan(CODEC_AV1, pix, Some(kind)), off);
            }
            // Unsupported codec stays in software.
            assert_eq!(hw_decode_plan(CODEC_PNG, PIX_NONE, Some(kind)), off);
        }

        // MPEG-2 and VC-1 have VA-API hwaccels but no Vulkan Video hwaccel in FFmpeg 9.1.
        assert_eq!(
            hw_decode_plan(CODEC_MPEG2, PIX_YUV420P, Some(HwKind::Vaapi)),
            hw_default
        );
        assert_eq!(
            hw_decode_plan(CODEC_VC1, PIX_YUV420P, Some(HwKind::Vaapi)),
            hw_default
        );
        assert_eq!(
            hw_decode_plan(CODEC_MPEG2, PIX_YUV420P, Some(HwKind::Vulkan)),
            off
        );
        assert_eq!(
            hw_decode_plan(CODEC_VC1, PIX_YUV420P, Some(HwKind::Vulkan)),
            off
        );
    }

    #[test]
    fn crop_from_raw_validates_bounds_and_offsets() {
        assert_eq!(
            crop_from_raw(1920, 1088, 1920, 1080, 0, 0),
            Some(CropRect {
                left: 0,
                top: 0,
                width: 1920,
                height: 1080,
            })
        );
        assert_eq!(
            crop_from_raw(1920, 1088, 1920, 1084, 16, 4),
            Some(CropRect {
                left: 16,
                top: 4,
                width: 1904,
                height: 1080,
            })
        );
        // Exact right/bottom boundary fits.
        assert_eq!(
            crop_from_raw(1920, 1088, 1920, 1088, 8, 8),
            Some(CropRect {
                left: 8,
                top: 8,
                width: 1912,
                height: 1080,
            })
        );

        // Negative or zero dimensions fail.
        assert_eq!(crop_from_raw(-1, 1088, 1920, 1080, 0, 0), None);
        assert_eq!(crop_from_raw(1920, -1, 1920, 1080, 0, 0), None);
        assert_eq!(crop_from_raw(1920, 1088, -1, 1080, 0, 0), None);
        assert_eq!(crop_from_raw(1920, 1088, 1920, -1, 0, 0), None);
        assert_eq!(crop_from_raw(1920, 1088, 0, 1080, 0, 0), None);
        assert_eq!(crop_from_raw(1920, 1088, 1920, 0, 0, 0), None);

        // Crop consuming entire width/height or exceeding frame size fails.
        assert_eq!(crop_from_raw(1920, 1088, 1920, 1080, 1920, 0), None);
        assert_eq!(crop_from_raw(1920, 1088, 1920, 1080, 1921, 0), None);
        assert_eq!(crop_from_raw(1920, 1088, 1920, 1080, 0, 1080), None);
        assert_eq!(crop_from_raw(1920, 1088, 1920, 1080, 0, 1081), None);

        // Exceeds coded bounds.
        assert_eq!(crop_from_raw(1920, 1080, 1921, 1080, 0, 0), None);
        assert_eq!(crop_from_raw(1920, 1080, 1920, 1081, 0, 0), None);

        // Overflowing usize crop offsets (on 64-bit targets).
        #[cfg(target_pointer_width = "64")]
        {
            let big = (u32::MAX as usize) + 1;
            assert_eq!(crop_from_raw(1920, 1088, 1920, 1080, big, 0), None);
            assert_eq!(crop_from_raw(1920, 1088, 1920, 1080, 0, big), None);
        }
    }

    #[test]
    fn semi_planar_from_sw_format_maps_nv12_and_p010() {
        assert_eq!(
            semi_planar_from_sw_format(PIX_NV12),
            Some(SemiPlanarFormat::Nv12)
        );
        assert_eq!(
            semi_planar_from_sw_format(PIX_P010LE),
            Some(SemiPlanarFormat::P010)
        );
        assert_eq!(semi_planar_from_sw_format(PIX_YUV420P), None);
        assert_eq!(semi_planar_from_sw_format(PIX_NONE), None);
    }

    fn one_plane_layer(format: u32, plane: RawDrmPlane) -> RawDrmLayer {
        RawDrmLayer {
            format,
            nb_planes: 1,
            planes: [
                plane,
                RawDrmPlane::default(),
                RawDrmPlane::default(),
                RawDrmPlane::default(),
            ],
        }
    }

    fn two_plane_layer(format: u32, p0: RawDrmPlane, p1: RawDrmPlane) -> RawDrmLayer {
        RawDrmLayer {
            format,
            nb_planes: 2,
            planes: [p0, p1, RawDrmPlane::default(), RawDrmPlane::default()],
        }
    }

    #[test]
    fn map_drm_layers_handles_separate_and_combined_nv12_and_p010() {
        let objects = [
            RawDrmObject {
                fd: 11,
                size: 3_133_440,
                modifier: 0x0200_0000_0000_0001,
            },
            RawDrmObject {
                fd: 12,
                size: 1_566_720,
                modifier: 0x0200_0000_0000_0002,
            },
        ];
        let p0 = RawDrmPlane {
            object_index: 0,
            offset: 0,
            pitch: 1920,
        };
        let p1 = RawDrmPlane {
            object_index: 1,
            offset: 64,
            pitch: 1920,
        };

        // Separate layers: NV12 (R8 + GR88)
        let (fmt, specs) = map_drm_layers(
            &objects,
            &[
                one_plane_layer(DRM_FORMAT_R8, p0),
                one_plane_layer(DRM_FORMAT_GR88, p1),
            ],
        )
        .unwrap();
        assert_eq!(fmt, SemiPlanarFormat::Nv12);
        assert_eq!(
            specs,
            [
                DrmLayerSpec {
                    fd: 11,
                    drm_fourcc: DRM_FORMAT_R8,
                    modifier: 0x0200_0000_0000_0001,
                    offset: 0,
                    pitch: 1920,
                    object_size: 3_133_440,
                },
                DrmLayerSpec {
                    fd: 12,
                    drm_fourcc: DRM_FORMAT_GR88,
                    modifier: 0x0200_0000_0000_0002,
                    offset: 64,
                    pitch: 1920,
                    object_size: 1_566_720,
                },
            ]
        );

        // Separate layers: P010 (R16 + GR32)
        let (fmt, specs) = map_drm_layers(
            &objects,
            &[
                one_plane_layer(DRM_FORMAT_R16, p0),
                one_plane_layer(DRM_FORMAT_GR1616, p1),
            ],
        )
        .unwrap();
        assert_eq!(fmt, SemiPlanarFormat::P010);
        assert_eq!(specs[0].drm_fourcc, DRM_FORMAT_R16);
        assert_eq!(specs[1].drm_fourcc, DRM_FORMAT_GR1616);

        // Combined single layer: NV12 and P010 (both planes referencing object 0)
        let combined_p1 = RawDrmPlane {
            object_index: 0,
            offset: 2_088_960,
            pitch: 1920,
        };
        let (fmt, specs) = map_drm_layers(
            &objects[..1],
            &[two_plane_layer(DRM_FORMAT_NV12, p0, combined_p1)],
        )
        .unwrap();
        assert_eq!(fmt, SemiPlanarFormat::Nv12);
        assert_eq!(specs[0].fd, 11);
        assert_eq!(specs[0].drm_fourcc, DRM_FORMAT_NV12);
        assert_eq!(specs[1].fd, 11);
        assert_eq!(specs[1].offset, 2_088_960);

        let (fmt, specs) = map_drm_layers(
            &objects[..1],
            &[two_plane_layer(DRM_FORMAT_P010, p0, combined_p1)],
        )
        .unwrap();
        assert_eq!(fmt, SemiPlanarFormat::P010);
        assert_eq!(specs[0].drm_fourcc, DRM_FORMAT_P010);
        assert_eq!(specs[1].drm_fourcc, DRM_FORMAT_P010);
    }

    #[test]
    fn map_drm_layers_rejects_bad_structure_and_fourccs() {
        let valid_obj = [RawDrmObject {
            fd: 0, // fd 0 is valid (non-negative)
            size: 1024,
            modifier: 0,
        }];
        let valid_plane = RawDrmPlane {
            object_index: 0,
            offset: 0,
            pitch: 64,
        };
        // fd == 0 succeeds.
        assert!(
            map_drm_layers(
                &valid_obj,
                &[
                    one_plane_layer(DRM_FORMAT_R8, valid_plane),
                    one_plane_layer(DRM_FORMAT_GR88, valid_plane),
                ]
            )
            .is_some()
        );

        // Wrong layer counts and plane counts (including populated plane[1] with nb_planes != 2).
        assert!(map_drm_layers(&valid_obj, &[]).is_none());
        let mut bad_single = two_plane_layer(DRM_FORMAT_NV12, valid_plane, valid_plane);
        bad_single.nb_planes = 1;
        assert!(map_drm_layers(&valid_obj, &[bad_single]).is_none());
        assert!(
            map_drm_layers(
                &valid_obj,
                &[
                    two_plane_layer(DRM_FORMAT_R8, valid_plane, valid_plane),
                    one_plane_layer(DRM_FORMAT_GR88, valid_plane),
                ]
            )
            .is_none()
        );
        assert!(
            map_drm_layers(
                &valid_obj,
                &[
                    one_plane_layer(DRM_FORMAT_R8, valid_plane),
                    two_plane_layer(DRM_FORMAT_GR88, valid_plane, valid_plane),
                ]
            )
            .is_none()
        );

        // Unknown / mismatched fourccs.
        assert!(
            map_drm_layers(
                &valid_obj,
                &[
                    one_plane_layer(DRM_FORMAT_R8, valid_plane),
                    one_plane_layer(DRM_FORMAT_GR1616, valid_plane),
                ]
            )
            .is_none()
        );
        assert!(
            map_drm_layers(
                &valid_obj,
                &[two_plane_layer(DRM_FORMAT_R8, valid_plane, valid_plane)]
            )
            .is_none()
        );
    }

    #[test]
    fn map_drm_layers_rejects_bad_objects_and_planes() {
        let valid_obj = [RawDrmObject {
            fd: 5,
            size: 1024,
            modifier: 0,
        }];
        let valid_plane = RawDrmPlane {
            object_index: 0,
            offset: 0,
            pitch: 64,
        };

        // Bad object index (negative or out of range).
        assert!(
            map_drm_layers(
                &valid_obj,
                &[
                    one_plane_layer(
                        DRM_FORMAT_R8,
                        RawDrmPlane {
                            object_index: -1,
                            ..valid_plane
                        }
                    ),
                    one_plane_layer(DRM_FORMAT_GR88, valid_plane),
                ]
            )
            .is_none()
        );
        assert!(
            map_drm_layers(
                &valid_obj,
                &[
                    one_plane_layer(DRM_FORMAT_R8, valid_plane),
                    one_plane_layer(
                        DRM_FORMAT_GR88,
                        RawDrmPlane {
                            object_index: 1,
                            ..valid_plane
                        }
                    ),
                ]
            )
            .is_none()
        );

        // Negative fd or zero object size.
        let neg_fd = [RawDrmObject {
            fd: -1,
            size: 1024,
            modifier: 0,
        }];
        assert!(
            map_drm_layers(
                &neg_fd,
                &[two_plane_layer(DRM_FORMAT_NV12, valid_plane, valid_plane)]
            )
            .is_none()
        );
        let zero_size = [RawDrmObject {
            fd: 5,
            size: 0,
            modifier: 0,
        }];
        assert!(
            map_drm_layers(
                &zero_size,
                &[two_plane_layer(DRM_FORMAT_NV12, valid_plane, valid_plane)]
            )
            .is_none()
        );

        // Negative offset, zero pitch, negative pitch.
        for bad_plane in [
            RawDrmPlane {
                offset: -1,
                ..valid_plane
            },
            RawDrmPlane {
                pitch: 0,
                ..valid_plane
            },
            RawDrmPlane {
                pitch: -64,
                ..valid_plane
            },
        ] {
            assert!(
                map_drm_layers(
                    &valid_obj,
                    &[two_plane_layer(DRM_FORMAT_NV12, bad_plane, valid_plane)]
                )
                .is_none()
            );
            assert!(
                map_drm_layers(
                    &valid_obj,
                    &[two_plane_layer(DRM_FORMAT_NV12, valid_plane, bad_plane)]
                )
                .is_none()
            );
        }
    }

    #[test]
    fn format_selection_usage_flags_and_discard_helpers_behave() {
        assert_eq!(choose_hw_format(&[100, PIX_YUV420P], 100), Some(100));
        assert_eq!(choose_hw_format(&[PIX_YUV420P], 100), None);

        assert_eq!(
            choose_fallback_sw_format(&[999, PIX_YUV420P10LE, PIX_YUV420P]),
            PIX_YUV420P10LE
        );
        assert_eq!(choose_fallback_sw_format(&[999, PIX_RGB24]), PIX_NONE);
        assert_eq!(choose_fallback_sw_format(&[]), PIX_NONE);

        let all = 0x0000_0001
            | 0x0000_0004
            | VK_IMAGE_USAGE_STORAGE_BIT
            | VK_IMAGE_USAGE_VIDEO_ENCODE_SRC_BIT_KHR;
        assert_eq!(vulkan_frames_usage(all), 0x0000_0001 | 0x0000_0004);
        assert_eq!(vulkan_frames_img_flags(), 0x0000_0108);

        assert_eq!(skip_frame_value(true), sys::AVDiscard::AVDISCARD_NONREF);
        assert_eq!(skip_frame_value(false), sys::AVDiscard::AVDISCARD_DEFAULT);

        assert_eq!(extra_hw_frames_cint(0), 0);
        assert_eq!(extra_hw_frames_cint(12), 12);
        assert_eq!(extra_hw_frames_cint(u32::MAX), c_int::MAX);
    }

    #[test]
    fn should_retry_software_triggers_only_on_first_frame_hw_errors() {
        let enosys = sys::AVERROR(sys::ENOSYS);
        assert!(should_retry_software(true, false, true, enosys));
        assert!(!should_retry_software(false, false, true, enosys));
        assert!(!should_retry_software(true, true, true, enosys));
        assert!(!should_retry_software(true, false, false, enosys));
        assert!(!should_retry_software(true, false, true, 0));
        assert!(!should_retry_software(true, false, true, AGAIN));
        assert!(!should_retry_software(true, false, true, sys::AVERROR_EOF));
    }

    #[test]
    fn pool_tracker_assigns_unique_ids_across_reconfigs_and_address_reuse() {
        let mut tracker = PoolTracker::default();
        // Software frame -> 0.
        assert_eq!(tracker.resolve(0, 0, 0), 0);

        // First pool at 0x1000.
        let id1 = tracker.resolve(0x1000, 1, 0x1000);
        assert!(id1 > 0);
        assert_eq!(tracker.resolve(0x1000, 1, 0x1000), id1);

        // Mid-stream reconfig (seq 2) allocates a new pool at 0x2000 while old 0x1000 frames still drain.
        assert_eq!(tracker.resolve(0x2000, 2, 0x1000), id1);
        let id2 = tracker.resolve(0x2000, 2, 0x2000);
        assert!(id2 > id1);
        assert_eq!(tracker.resolve(0x2000, 2, 0x2000), id2);

        // Reconfig (seq 3) reuses freed address 0x1000 -> must get a fresh id3 != id1!
        let id3 = tracker.resolve(0x1000, 3, 0x1000);
        assert!(id3 > id2);
        assert_eq!(tracker.resolve(0x1000, 3, 0x1000), id3);

        // Wrap around the 4-slot table cleanly.
        let id4 = tracker.resolve(0x3000, 4, 0x3000);
        let id5 = tracker.resolve(0x4000, 5, 0x4000);
        let id6 = tracker.resolve(0x5000, 6, 0x5000);
        assert!(id4 > id3 && id5 > id4 && id6 > id5);

        // Frame from an untracked pool when `avctx_frames_ptr` is 0 or unchanged still receives a fresh id.
        let id7 = tracker.resolve(0, 6, 0x9000);
        assert!(id7 > id6);
        assert_eq!(tracker.resolve(0, 6, 0x9000), id7);
    }
}
