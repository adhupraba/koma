//! GPU plane and intermediate texture pools owned by [`crate::renderer::Renderer`].
//!
//! Textures and bind groups are allocated only when the source size, format, target size, or scaler changes
//! (step 5 design, section 5.3).

use koma_core::PixelFormat;
use koma_core::hw::SemiPlanarFormat;

use crate::ambient;
use crate::glass::GlassTextures;
use crate::layout::{self, Rect};
use crate::renderer::Scaler;
use crate::uniforms::{self, GLOW_OFFSET, SCALE_SIZE, ScaleMode};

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

/// What the convert and ambient sum bind groups of a converted texture bind besides the texture itself.
pub(crate) struct ConvertTargets<'a> {
    /// Group 1 of the convert pipelines.
    pub(crate) target_layout: &'a wgpu::BindGroupLayout,
    /// The ambient sum pass's only group.
    pub(crate) sum_layout: &'a wgpu::BindGroupLayout,
    /// The histogram the convert pass counts into.
    pub(crate) histogram: &'a wgpu::Buffer,
    /// The 48 × 24 ambient copy the sum pass writes.
    pub(crate) ambient_view: &'a wgpu::TextureView,
}

/// Pooled source-sized linear `Rgba16Float` intermediate texture shared across planar, semi-planar, and GPU paths.
pub(crate) struct ConvertedTexture {
    pub(crate) size: (u32, u32),
    pub(crate) generation: u64,
    #[cfg(test)]
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    /// Group 1 of the convert pipelines: this texture's storage view, the histogram and the ambient partial sums.
    pub(crate) bind_group: wgpu::BindGroup,
    /// The ambient partial sums: one `vec4<u32>` per convert tile and cell it may overlap.
    #[cfg(test)]
    pub(crate) partials: wgpu::Buffer,
    /// The ambient sum pass's group: its uniforms, the partial sums, this texture and the ambient copy.
    pub(crate) sum_bind_group: wgpu::BindGroup,
}

impl ConvertedTexture {
    /// Returns the pooled `Rgba16Float` intermediate for `size`, rebuilding it, its partial sums and its bind groups
    /// (from `targets`) only when `(width, height)` changes.
    pub(crate) fn ensure<'a>(
        slot: &'a mut Option<Self>,
        device: &wgpu::Device,
        size: (u32, u32),
        targets: &ConvertTargets<'_>,
    ) -> &'a Self {
        if slot.as_ref().is_none_or(|existing| existing.size != size) {
            let generation = slot.as_ref().map_or(1, |existing| existing.generation + 1);
            let texture = create_2d(
                device,
                "koma converted linear",
                size.0,
                size.1,
                wgpu::TextureFormat::Rgba16Float,
                wgpu::TextureUsages::STORAGE_BINDING
                    .union(wgpu::TextureUsages::TEXTURE_BINDING)
                    .union(wgpu::TextureUsages::COPY_SRC),
            );
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            // Tests also copy the partial sums out.
            let usage = wgpu::BufferUsages::STORAGE;
            #[cfg(test)]
            let usage = usage.union(wgpu::BufferUsages::COPY_SRC);
            let partials = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("koma ambient partial sums"),
                size: ambient::partial_sums(size) * 16,
                usage,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("koma convert target bind group"),
                layout: targets.target_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: targets.histogram.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: partials.as_entire_binding(),
                    },
                ],
            });
            let sum_uniforms = mapped_uniform(
                device,
                "koma ambient sum uniforms",
                &uniforms::ambient_sum_uniforms(size),
            );
            let sum_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("koma ambient sum bind group"),
                layout: targets.sum_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: sum_uniforms.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: partials.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(targets.ambient_view),
                    },
                ],
            });
            *slot = Some(Self {
                size,
                generation,
                #[cfg(test)]
                texture,
                view,
                bind_group,
                #[cfg(test)]
                partials,
                sum_bind_group,
            });
        }
        #[allow(clippy::expect_used)] // invariant: populated above when absent or mismatched
        slot.as_ref()
            .expect("invariant: converted texture initialised")
    }
}

/// Pooled Y, Cb, Cr plane textures and the planar convert bind group.
pub(crate) struct PlanarTextures {
    key: SourceKey,
    pub(crate) plane_sizes: [(u32, u32); 3],
    pub(crate) planes: [wgpu::Texture; 3],
    pub(crate) convert_bind_group: wgpu::BindGroup,
}

impl PlanarTextures {
    /// Returns the pooled planar source textures for `key`, rebuilding only when the size or format changed.
    pub(crate) fn ensure<'a>(
        slot: &'a mut Option<Self>,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        key: SourceKey,
        info: PlaneFormat,
    ) -> &'a Self {
        if slot.as_ref().is_none_or(|existing| existing.key != key) {
            *slot = Some(Self::new(device, layout, uniforms, key, info));
        }
        #[allow(clippy::expect_used)] // invariant: populated above when absent or mismatched
        slot.as_ref()
            .expect("invariant: planar textures initialised")
    }

    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        key: SourceKey,
        info: PlaneFormat,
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
        Self {
            key,
            plane_sizes,
            planes,
            convert_bind_group,
        }
    }
}

/// Identifies a semi-planar upload texture allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SemiPlanarKey {
    pub(crate) coded_width: u32,
    pub(crate) coded_height: u32,
    pub(crate) format: SemiPlanarFormat,
}

/// Pooled semi-planar `Y` and interleaved `CbCr` upload textures and bind group.
pub(crate) struct SemiPlanarTextures {
    key: SemiPlanarKey,
    pub(crate) y_size: (u32, u32),
    pub(crate) uv_size: (u32, u32),
    pub(crate) y_plane: wgpu::Texture,
    pub(crate) uv_plane: wgpu::Texture,
    pub(crate) convert_bind_group: wgpu::BindGroup,
}

impl SemiPlanarTextures {
    /// Returns the pooled semi-planar upload textures for `key`, rebuilding only when coded size or format changes.
    pub(crate) fn ensure<'a>(
        slot: &'a mut Option<Self>,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        key: SemiPlanarKey,
    ) -> &'a Self {
        if slot.as_ref().is_none_or(|existing| existing.key != key) {
            *slot = Some(Self::new(device, layout, uniforms, key));
        }
        #[allow(clippy::expect_used)] // invariant: populated above when absent or mismatched
        slot.as_ref()
            .expect("invariant: semi-planar textures initialised")
    }

    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        key: SemiPlanarKey,
    ) -> Self {
        let (y_fmt, uv_fmt) = match key.format {
            SemiPlanarFormat::Nv12 => (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm),
            SemiPlanarFormat::P010 => (
                wgpu::TextureFormat::R16Unorm,
                wgpu::TextureFormat::Rg16Unorm,
            ),
        };
        let y_size = (key.coded_width, key.coded_height);
        let uv_size = SemiPlanarFormat::chroma_dimensions(key.coded_width, key.coded_height);
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let y_plane = create_2d(
            device,
            "koma semi plane y",
            y_size.0,
            y_size.1,
            y_fmt,
            usage,
        );
        let uv_plane = create_2d(
            device,
            "koma semi plane uv",
            uv_size.0,
            uv_size.1,
            uv_fmt,
            usage,
        );
        let y_view = y_plane.create_view(&wgpu::TextureViewDescriptor::default());
        let uv_view = uv_plane.create_view(&wgpu::TextureViewDescriptor::default());
        let convert_bind_group =
            semi_planar_bind_group(device, layout, uniforms, &y_view, &uv_view);
        Self {
            key,
            y_size,
            uv_size,
            y_plane,
            uv_plane,
            convert_bind_group,
        }
    }
}

/// Builds a bind group for `convert_semi.wgsl` binding `uniforms`, luma `y_view`, and interleaved chroma `uv_view`.
pub(crate) fn semi_planar_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    y_view: &wgpu::TextureView,
    uv_view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("koma convert semi bind group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(y_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(uv_view),
            },
        ],
    })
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

/// A scale pass uniform buffer and the bytes every draw writes into it.
pub(crate) struct ScaleUniforms {
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) bytes: [u8; SCALE_SIZE],
}

impl ScaleUniforms {
    fn new(device: &wgpu::Device, label: &str, bytes: [u8; SCALE_SIZE]) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: SCALE_SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { buffer, bytes }
    }

    /// The bytes a draw writes: the pass's own fields with the draw's `glow` vector.
    pub(crate) fn with_glow(&self, glow: [u8; 16]) -> [u8; SCALE_SIZE] {
        let mut bytes = self.bytes;
        bytes[GLOW_OFFSET..].copy_from_slice(&glow);
        bytes
    }
}

/// Bind groups, uniforms and intermediate view for single-pass bilinear or two-pass separable Catmull-Rom scaling.
pub(crate) enum ScalePasses {
    Bilinear {
        bind_group: wgpu::BindGroup,
        uniforms: ScaleUniforms,
    },
    Bicubic {
        intermediate_view: wgpu::TextureView,
        horiz_bind_group: wgpu::BindGroup,
        horiz_uniforms: ScaleUniforms,
        vert_bind_group: wgpu::BindGroup,
        vert_uniforms: ScaleUniforms,
    },
}

/// The textures the scale passes read: the converted picture and the ambient copy.
#[derive(Clone, Copy)]
pub(crate) struct SourceViews<'a> {
    pub(crate) converted: &'a wgpu::TextureView,
    pub(crate) ambient: &'a wgpu::TextureView,
}

/// Pooled target-sized linear `Rgba16Float` texture, scale pass resources, and output bind group.
pub(crate) struct TargetTextures {
    key: TargetKey,
    #[cfg(test)]
    pub(crate) scaled: wgpu::Texture,
    pub(crate) scaled_view: wgpu::TextureView,
    pub(crate) passes: ScalePasses,
    pub(crate) output_bind_group: wgpu::BindGroup,
    /// The glass intermediates, made by the first draw at this key that asks for glass.
    pub(crate) glass: Option<GlassTextures>,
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
        views: SourceViews<'_>,
        key: TargetKey,
    ) -> &'a mut Self {
        if slot.as_ref().is_none_or(|existing| existing.key != key) {
            *slot = Some(Self::new(
                device,
                scale_layout,
                output_layout,
                output_uniforms,
                views,
                key,
            ));
        }
        #[allow(clippy::expect_used)] // invariant: populated above when absent or mismatched
        slot.as_mut()
            .expect("invariant: target textures initialised")
    }

    fn new(
        device: &wgpu::Device,
        scale_layout: &wgpu::BindGroupLayout,
        output_layout: &wgpu::BindGroupLayout,
        output_uniforms: &wgpu::Buffer,
        views: SourceViews<'_>,
        key: TargetKey,
    ) -> Self {
        #[allow(clippy::expect_used)]
        // invariant: SourceFrame::check and wgpu::Texture guarantee non-zero sizes
        let rect = layout::letterbox(key.src_size, key.sample_aspect, key.target_size)
            .expect("invariant: non-empty source and target sizes");
        let scaled = scaled_texture(device, key.target_size);
        let scaled_view = scaled.create_view(&wgpu::TextureViewDescriptor::default());

        let passes = match key.scaler {
            Scaler::Bilinear => {
                let bytes = uniforms::scale_uniforms(key.src_size, rect, ScaleMode::Bilinear);
                let uniforms = ScaleUniforms::new(device, "koma scale bilinear uniforms", bytes);
                let bind_group = scale_bind_group(
                    device,
                    "koma scale bilinear",
                    scale_layout,
                    &uniforms.buffer,
                    views.converted,
                    views.ambient,
                );
                ScalePasses::Bilinear {
                    bind_group,
                    uniforms,
                }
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
                let horiz_uniforms =
                    ScaleUniforms::new(device, "koma scale horiz uniforms", horiz_bytes);
                let horiz_bind_group = scale_bind_group(
                    device,
                    "koma scale horiz",
                    scale_layout,
                    &horiz_uniforms.buffer,
                    views.converted,
                    views.ambient,
                );
                let vert_bytes = uniforms::scale_uniforms(
                    (rect.width, key.src_size.1),
                    rect,
                    ScaleMode::BicubicVertical,
                );
                let vert_uniforms =
                    ScaleUniforms::new(device, "koma scale vert uniforms", vert_bytes);
                let vert_bind_group = scale_bind_group(
                    device,
                    "koma scale vert",
                    scale_layout,
                    &vert_uniforms.buffer,
                    &intermediate_view,
                    views.ambient,
                );
                ScalePasses::Bicubic {
                    intermediate_view,
                    horiz_bind_group,
                    horiz_uniforms,
                    vert_bind_group,
                    vert_uniforms,
                }
            }
        };

        Self {
            key,
            #[cfg(test)]
            scaled,
            output_bind_group: texture_uniform_bind_group(
                device,
                "koma output",
                output_layout,
                output_uniforms,
                &scaled_view,
            ),
            scaled_view,
            passes,
            glass: None,
        }
    }
}

/// The target-sized linear texture: drawn by the scale pass and read by the output pass (tests also copy it out).
fn scaled_texture(device: &wgpu::Device, size: (u32, u32)) -> wgpu::Texture {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::TEXTURE_BINDING);
    #[cfg(test)]
    let usage = usage.union(wgpu::TextureUsages::COPY_SRC);
    create_2d(
        device,
        "koma scaled linear",
        size.0,
        size.1,
        wgpu::TextureFormat::Rgba16Float,
        usage,
    )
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

/// A scale pass bind group: its uniforms, the picture it scales, and the ambient copy it draws the glow from.
fn scale_bind_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    source_view: &wgpu::TextureView,
    ambient_view: &wgpu::TextureView,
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
                resource: wgpu::BindingResource::TextureView(source_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(ambient_view),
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
