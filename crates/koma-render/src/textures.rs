//! GPU plane and intermediate texture pools owned by [`crate::renderer::Renderer`].
//!
//! Textures and bind groups are allocated only when the source size, format, target size, or scaler changes
//! (step 5 design, section 5.3).

use koma_core::PixelFormat;

use crate::layout::{self, Rect};
use crate::renderer::Scaler;
use crate::uniforms::{self, ScaleMode};

/// Bit depth, chroma subsampling shifts, and plane texture format for a supported planar YUV format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlaneFormat {
    pub(crate) bits: u32,
    pub(crate) chroma_shift: (u32, u32),
    pub(crate) texture_format: wgpu::TextureFormat,
}

impl PlaneFormat {
    /// Returns the texture upload parameters for `format`, or `None` for unsupported formats.
    pub(crate) const fn from_pixel_format(format: PixelFormat) -> Option<Self> {
        let (bits, chroma_shift, texture_format) = match format {
            PixelFormat::Yuv420p => (8, (1, 1), wgpu::TextureFormat::R8Uint),
            PixelFormat::Yuv422p => (8, (1, 0), wgpu::TextureFormat::R8Uint),
            PixelFormat::Yuv444p => (8, (0, 0), wgpu::TextureFormat::R8Uint),
            PixelFormat::Yuv420p10 => (10, (1, 1), wgpu::TextureFormat::R16Uint),
            PixelFormat::Yuv422p10 => (10, (1, 0), wgpu::TextureFormat::R16Uint),
            PixelFormat::Yuv444p10 => (10, (0, 0), wgpu::TextureFormat::R16Uint),
            PixelFormat::Yuv420p12 => (12, (1, 1), wgpu::TextureFormat::R16Uint),
            PixelFormat::Yuv422p12 => (12, (1, 0), wgpu::TextureFormat::R16Uint),
            PixelFormat::Yuv444p12 => (12, (0, 0), wgpu::TextureFormat::R16Uint),
            _ => return None,
        };
        Some(Self {
            bits,
            chroma_shift,
            texture_format,
        })
    }

    /// Bytes per sample (1 for 8-bit formats, 2 for 10- and 12-bit formats).
    pub(crate) const fn bytes_per_sample(self) -> usize {
        if self.bits == 8 { 1 } else { 2 }
    }

    /// Chroma plane width and height for a luma plane of `(width, height)`, rounding odd sizes up.
    pub(crate) const fn chroma_size(self, width: u32, height: u32) -> (u32, u32) {
        (
            width.div_ceil(1 << self.chroma_shift.0),
            height.div_ceil(1 << self.chroma_shift.1),
        )
    }
}

/// Identifies a source-sized GPU resource allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SourceKey {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: PixelFormat,
}

/// Dimensions and aspect ratio of the currently uploaded frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ActiveFrame {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) sample_aspect: (u32, u32),
}

/// Pooled Y, Cb, Cr plane textures, the source-sized linear `Rgba16Float` converted texture, and the convert bind group.
pub(crate) struct SourceTextures {
    key: SourceKey,
    pub(crate) generation: u64,
    pub(crate) active: Option<ActiveFrame>,
    pub(crate) plane_sizes: [(u32, u32); 3],
    pub(crate) planes: [wgpu::Texture; 3],
    #[cfg(test)]
    pub(crate) converted: wgpu::Texture,
    pub(crate) converted_view: wgpu::TextureView,
    pub(crate) convert_bind_group: wgpu::BindGroup,
}

impl SourceTextures {
    /// Returns the pooled source textures for `key`, rebuilding only when the size or format changed.
    pub(crate) fn ensure<'a>(
        slot: &'a mut Option<Self>,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        key: SourceKey,
        info: PlaneFormat,
    ) -> &'a mut Self {
        if slot.as_ref().is_none_or(|existing| existing.key != key) {
            let generation = slot.as_ref().map_or(1, |existing| existing.generation + 1);
            *slot = Some(Self::new(device, layout, uniforms, key, info, generation));
        }
        #[allow(clippy::expect_used)] // invariant: populated above when absent or mismatched
        slot.as_mut()
            .expect("invariant: source textures initialised")
    }

    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        key: SourceKey,
        info: PlaneFormat,
        generation: u64,
    ) -> Self {
        let chroma = info.chroma_size(key.width, key.height);
        let plane_sizes = [(key.width, key.height), chroma, chroma];
        let labels = ["koma plane y", "koma plane cb", "koma plane cr"];
        let planes = std::array::from_fn(|i| {
            let (width, height) = plane_sizes[i];
            create_2d(
                device,
                labels[i],
                width,
                height,
                info.texture_format,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            )
        });
        let views = [
            planes[0].create_view(&wgpu::TextureViewDescriptor::default()),
            planes[1].create_view(&wgpu::TextureViewDescriptor::default()),
            planes[2].create_view(&wgpu::TextureViewDescriptor::default()),
        ];
        let convert_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("koma convert bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&views[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&views[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&views[2]),
                },
            ],
        });
        let converted = create_2d(
            device,
            "koma converted linear",
            key.width,
            key.height,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let converted_view = converted.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            key,
            generation,
            active: None,
            plane_sizes,
            planes,
            #[cfg(test)]
            converted,
            converted_view,
            convert_bind_group,
        }
    }
}

/// Identifies a target-sized scale and output resource allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TargetKey {
    pub(crate) src_size: (u32, u32),
    pub(crate) sample_aspect: (u32, u32),
    pub(crate) target_size: (u32, u32),
    pub(crate) scaler: Scaler,
    pub(crate) source_generation: u64,
}

/// Bind groups and intermediate view for single-pass bilinear or two-pass separable Catmull-Rom scaling.
pub(crate) enum ScalePasses {
    Bilinear {
        bind_group: wgpu::BindGroup,
    },
    Bicubic {
        intermediate_view: wgpu::TextureView,
        horiz_bind_group: wgpu::BindGroup,
        vert_bind_group: wgpu::BindGroup,
    },
}

/// Pooled target-sized linear `Rgba16Float` texture, scale pass resources, and output bind group.
pub(crate) struct TargetTextures {
    key: TargetKey,
    #[cfg(test)]
    pub(crate) scaled: wgpu::Texture,
    pub(crate) scaled_view: wgpu::TextureView,
    pub(crate) passes: ScalePasses,
    pub(crate) output_bind_group: wgpu::BindGroup,
}

impl TargetTextures {
    /// Returns the pooled target textures and bind groups for `key`, rebuilding only when `key` changes.
    #[allow(clippy::too_many_arguments)] // GPU resource handles needed only when rebuilding the cache
    pub(crate) fn ensure<'a>(
        slot: &'a mut Option<Self>,
        device: &wgpu::Device,
        scale_layout: &wgpu::BindGroupLayout,
        output_layout: &wgpu::BindGroupLayout,
        output_uniforms: &wgpu::Buffer,
        converted_view: &wgpu::TextureView,
        key: TargetKey,
    ) -> &'a Self {
        if slot.as_ref().is_none_or(|existing| existing.key != key) {
            *slot = Some(Self::new(
                device,
                scale_layout,
                output_layout,
                output_uniforms,
                converted_view,
                key,
            ));
        }
        #[allow(clippy::expect_used)] // invariant: populated above when absent or mismatched
        slot.as_ref()
            .expect("invariant: target textures initialised")
    }

    fn new(
        device: &wgpu::Device,
        scale_layout: &wgpu::BindGroupLayout,
        output_layout: &wgpu::BindGroupLayout,
        output_uniforms: &wgpu::Buffer,
        converted_view: &wgpu::TextureView,
        key: TargetKey,
    ) -> Self {
        #[allow(clippy::expect_used)]
        // invariant: SourceFrame::check and wgpu::Texture guarantee non-zero sizes
        let rect = layout::letterbox(key.src_size, key.sample_aspect, key.target_size)
            .expect("invariant: non-empty source and target sizes");
        let scaled = create_2d(
            device,
            "koma scaled linear",
            key.target_size.0,
            key.target_size.1,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let scaled_view = scaled.create_view(&wgpu::TextureViewDescriptor::default());

        let passes = match key.scaler {
            Scaler::Bilinear => {
                let bytes = uniforms::scale_uniforms(key.src_size, rect, ScaleMode::Bilinear);
                let buffer = mapped_uniform(device, "koma scale bilinear uniforms", &bytes);
                let bind_group = texture_uniform_bind_group(
                    device,
                    "koma scale bilinear",
                    scale_layout,
                    &buffer,
                    converted_view,
                );
                ScalePasses::Bilinear { bind_group }
            }
            Scaler::Bicubic => {
                let intermediate = create_2d(
                    device,
                    "koma scale bicubic horiz",
                    rect.width,
                    key.src_size.1,
                    wgpu::TextureFormat::Rgba16Float,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                let intermediate_view =
                    intermediate.create_view(&wgpu::TextureViewDescriptor::default());
                let horiz_rect = Rect {
                    x: 0,
                    y: 0,
                    width: rect.width,
                    height: key.src_size.1,
                };
                let horiz_bytes = uniforms::scale_uniforms(
                    key.src_size,
                    horiz_rect,
                    ScaleMode::BicubicHorizontal,
                );
                let horiz_buf = mapped_uniform(device, "koma scale horiz uniforms", &horiz_bytes);
                let horiz_bind_group = texture_uniform_bind_group(
                    device,
                    "koma scale horiz",
                    scale_layout,
                    &horiz_buf,
                    converted_view,
                );
                let vert_bytes = uniforms::scale_uniforms(
                    (rect.width, key.src_size.1),
                    rect,
                    ScaleMode::BicubicVertical,
                );
                let vert_buf = mapped_uniform(device, "koma scale vert uniforms", &vert_bytes);
                let vert_bind_group = texture_uniform_bind_group(
                    device,
                    "koma scale vert",
                    scale_layout,
                    &vert_buf,
                    &intermediate_view,
                );
                ScalePasses::Bicubic {
                    intermediate_view,
                    horiz_bind_group,
                    vert_bind_group,
                }
            }
        };

        let output_bind_group = texture_uniform_bind_group(
            device,
            "koma output",
            output_layout,
            output_uniforms,
            &scaled_view,
        );
        Self {
            key,
            #[cfg(test)]
            scaled,
            scaled_view,
            passes,
            output_bind_group,
        }
    }
}

/// Creates a uniform buffer initialised with `bytes` via `mapped_at_creation`.
pub(crate) fn mapped_uniform(device: &wgpu::Device, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM,
        mapped_at_creation: true,
    });
    #[allow(clippy::expect_used)]
    // invariant: buffer was just created with mapped_at_creation: true
    buffer
        .slice(..)
        .get_mapped_range_mut()
        .expect("invariant: newly mapped uniform buffer is mappable")
        .copy_from_slice(bytes);
    buffer.unmap();
    buffer
}

fn texture_uniform_bind_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    texture_view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(texture_view),
            },
        ],
    })
}

/// Converts a validated multi-row plane stride to `u32` for `wgpu::TexelCopyBufferLayout`.
pub(crate) fn stride_bytes(stride: usize) -> u32 {
    #[allow(clippy::expect_used)]
    // invariant: SourceFrame::check verified multi-row stride fits in memory
    u32::try_from(stride).expect("invariant: plane stride fits in u32")
}

pub(crate) fn create_2d(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}
