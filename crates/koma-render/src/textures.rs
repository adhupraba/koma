//! GPU plane and intermediate texture pools owned by [`crate::renderer::Renderer`].
//!
//! Textures and bind groups are allocated only when the source size or format changes (step 5 design, section 5.3).

use koma_core::PixelFormat;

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

/// Dimensions of the currently uploaded frame (used to size the convert pass and letterbox).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ActiveFrame {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Pooled Y, Cb, Cr plane textures, the source-sized linear `Rgba16Float` converted texture, and the convert bind group.
pub(crate) struct SourceTextures {
    key: SourceKey,
    pub(crate) active: Option<ActiveFrame>,
    pub(crate) plane_sizes: [(u32, u32); 3],
    pub(crate) planes: [wgpu::Texture; 3],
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
            *slot = Some(Self::new(device, layout, uniforms, key, info));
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
            active: None,
            plane_sizes,
            planes,
            converted,
            converted_view,
            convert_bind_group,
        }
    }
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
