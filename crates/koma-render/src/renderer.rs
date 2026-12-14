//! GPU video renderer: converts planar YUV frames to linear BT.709, scales with letterboxing, and encodes for the
//! target texture (step 5 design, sections 5.3 and 5.4).

use std::num::NonZeroU64;

use crate::colour::{self, Transfer};
use crate::frame::{RenderError, SourceFrame};
use crate::staging::{Slot, return_slot};
use crate::textures::{
    ActiveFrame, PlaneFormat, ScalePasses, SourceKey, SourceTextures, TargetKey, TargetTextures,
    mapped_uniform, stride_bytes,
};
use crate::tonemap::{self, Curve};
use crate::uniforms::{self, CONVERT_SIZE, OUTPUT_SIZE, OutputEncoding, SCALE_SIZE};

/// How the picture is scaled from its source size to the letterbox rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scaler {
    /// Bilinear interpolation.
    Bilinear,
    /// Separable Catmull-Rom bicubic interpolation.
    Bicubic,
}

/// How linear light is encoded for the target texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Encoding {
    /// 8-bit sRGB into an `Rgba8Unorm` texture, with ordered dithering.
    Srgb8,
}

/// Parameters controlling how [`Renderer::draw`] produces the target picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    /// Resampling filter for scaling to the letterbox rectangle.
    pub scaler: Scaler,
    /// Transfer encoding of the target texture.
    pub encoding: Encoding,
}

/// Number of timestamp query slots written by [`Renderer::draw_timed`] (begin and end for convert, scale, output).
pub const TIMESTAMP_COUNT: u32 = 6;

/// Owns the GPU pipelines, uniform buffers, and pooled textures for rendering video frames.
pub struct Renderer {
    convert_pipeline: wgpu::RenderPipeline,
    convert_layout: wgpu::BindGroupLayout,
    convert_uniforms: wgpu::Buffer,
    scale_pipeline: wgpu::RenderPipeline,
    scale_layout: wgpu::BindGroupLayout,
    output_pipeline: wgpu::RenderPipeline,
    output_layout: wgpu::BindGroupLayout,
    output_uniforms: wgpu::Buffer,
    source: Option<SourceTextures>,
    target: Option<TargetTextures>,
}

impl Renderer {
    /// Builds the rendering pipelines and layouts once for `device`.
    #[must_use]
    pub fn new(device: &wgpu::Device) -> Self {
        let convert_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("koma convert uniforms"),
            size: CONVERT_SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let convert_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koma convert layout"),
            entries: &[
                uniform_entry(0, CONVERT_SIZE),
                texture_entry(1, wgpu::TextureSampleType::Uint),
                texture_entry(2, wgpu::TextureSampleType::Uint),
                texture_entry(3, wgpu::TextureSampleType::Uint),
            ],
        });
        let convert_pipeline = fullscreen_pipeline(
            device,
            "koma convert",
            &convert_layout,
            include_str!("shaders/convert.wgsl"),
            wgpu::TextureFormat::Rgba16Float,
        );

        let scale_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koma scale layout"),
            entries: &[
                uniform_entry(0, SCALE_SIZE),
                texture_entry(1, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        });
        let scale_pipeline = fullscreen_pipeline(
            device,
            "koma scale",
            &scale_layout,
            include_str!("shaders/scale.wgsl"),
            wgpu::TextureFormat::Rgba16Float,
        );

        let output_bytes = uniforms::output_uniforms(OutputEncoding::Srgb8);
        let output_uniforms = mapped_uniform(device, "koma output uniforms", &output_bytes);
        let output_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koma output layout"),
            entries: &[
                uniform_entry(0, OUTPUT_SIZE),
                texture_entry(1, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        });
        let output_pipeline = fullscreen_pipeline(
            device,
            "koma output",
            &output_layout,
            include_str!("shaders/output.wgsl"),
            wgpu::TextureFormat::Rgba8Unorm,
        );

        Self {
            convert_pipeline,
            convert_layout,
            convert_uniforms,
            scale_pipeline,
            scale_layout,
            output_pipeline,
            output_layout,
            output_uniforms,
            source: None,
            target: None,
        }
    }

    /// Validates and uploads `frame`'s planes and colour parameters onto the GPU.
    ///
    /// On validation failure, forgets any previously uploaded frame so the next [`Renderer::draw`] clears to black.
    ///
    /// # Errors
    /// Returns [`RenderError::UnsupportedFormat`] or [`RenderError::PlaneMismatch`] when [`SourceFrame::check`] fails.
    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &SourceFrame<'_>,
    ) -> Result<(), RenderError> {
        if let Some(source) = &mut self.source {
            source.active = None;
        }
        let info =
            PlaneFormat::from_pixel_format(frame.format).ok_or(RenderError::UnsupportedFormat)?;
        frame.check()?;

        let key = SourceKey {
            width: frame.width,
            height: frame.height,
            format: frame.format,
        };
        let textures = SourceTextures::ensure(
            &mut self.source,
            device,
            &self.convert_layout,
            &self.convert_uniforms,
            key,
            info,
        );
        for (index, plane) in frame.planes.iter().enumerate() {
            let (width, height) = textures.plane_sizes[index];
            let bytes_per_row = (height > 1).then(|| stride_bytes(plane.stride));
            queue.write_texture(
                textures.planes[index].as_image_copy(),
                plane.data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row,
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }

        let bytes = pack_convert_uniforms(frame, info);
        queue.write_buffer(&self.convert_uniforms, 0, &bytes);
        textures.active = Some(ActiveFrame {
            width: frame.width,
            height: frame.height,
            sample_aspect: frame.sample_aspect,
        });
        Ok(())
    }

    /// Records the buffer-to-texture copies for a pre-staged frame into `encoder` and schedules the staging buffer to
    /// re-map and return to its [`crate::Staging`] ring once the submission finishes.
    ///
    /// The caller must submit `encoder` (and poll or submit subsequent work) for the slot to return to its ring.
    pub fn upload_staged(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        slot: Slot,
    ) {
        let (buffer, pool, meta) = slot.into_parts();
        let key = SourceKey {
            width: meta.width,
            height: meta.height,
            format: meta.format,
        };
        let textures = SourceTextures::ensure(
            &mut self.source,
            device,
            &self.convert_layout,
            &self.convert_uniforms,
            key,
            meta.info,
        );
        for index in 0..3 {
            let (width, height) = meta.plane_sizes[index];
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: meta.offsets[index] as u64,
                        bytes_per_row: Some(meta.padded_strides[index]),
                        rows_per_image: None,
                    },
                },
                textures.planes[index].as_image_copy(),
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        queue.write_buffer(&self.convert_uniforms, 0, &meta.uniforms);
        let returned = buffer.clone();
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Write, .., move |result| {
            return_slot(&pool, returned, result.is_ok());
        });
        textures.active = Some(ActiveFrame {
            width: meta.width,
            height: meta.height,
            sample_aspect: meta.sample_aspect,
        });
    }

    /// Records the rendering passes for the last uploaded frame into `encoder`, targeting `target`.
    ///
    /// When no frame is uploaded (or the last [`Renderer::upload`] failed), clears `target` to opaque black.
    ///
    /// # Errors
    /// Returns [`RenderError::UnsupportedFormat`] when `target`'s format does not match the requested output.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        output: Output,
    ) -> Result<(), RenderError> {
        let _ = self.draw_inner(device, encoder, target, output, None)?;
        Ok(())
    }

    /// Records the same rendering passes as [`Renderer::draw`], writing [`TIMESTAMP_COUNT`] GPU timestamps into
    /// `query_set` (indices `0..2` convert, `2..4` scale, `4..6` output).
    ///
    /// Returns `Ok(true)` when the three passes ran and wrote all [`TIMESTAMP_COUNT`] timestamps, or `Ok(false)` when
    /// no frame is uploaded (in which case `target` is cleared to opaque black and no timestamps are written, so the
    /// caller must not resolve `query_set`).
    ///
    /// Requires [`wgpu::Features::TIMESTAMP_QUERY`] on `device`.
    ///
    /// # Errors
    /// Returns [`RenderError::UnsupportedFormat`] when `target`'s format does not match the requested output.
    pub fn draw_timed(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        output: Output,
        query_set: &wgpu::QuerySet,
    ) -> Result<bool, RenderError> {
        self.draw_inner(device, encoder, target, output, Some(query_set))
    }

    fn draw_inner(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        output: Output,
        timestamps: Option<&wgpu::QuerySet>,
    ) -> Result<bool, RenderError> {
        let Encoding::Srgb8 = output.encoding;
        if target.format() != wgpu::TextureFormat::Rgba8Unorm {
            return Err(RenderError::UnsupportedFormat);
        }
        let Some((source, frame)) = self
            .source
            .as_ref()
            .and_then(|source| source.active.map(|active| (source, active)))
        else {
            clear_black(encoder, target);
            return Ok(false);
        };

        run_fullscreen_pass(
            encoder,
            "koma convert",
            &source.converted_view,
            &self.convert_pipeline,
            &source.convert_bind_group,
            pass_timestamps(timestamps, Some(0), Some(1)),
        );

        let target_key = TargetKey {
            src_size: (frame.width, frame.height),
            sample_aspect: frame.sample_aspect,
            target_size: (target.width(), target.height()),
            scaler: output.scaler,
            source_generation: source.generation,
        };
        let target_tex = TargetTextures::ensure(
            &mut self.target,
            device,
            &self.scale_layout,
            &self.output_layout,
            &self.output_uniforms,
            &source.converted_view,
            target_key,
        );
        match &target_tex.passes {
            ScalePasses::Bilinear { bind_group } => {
                run_fullscreen_pass(
                    encoder,
                    "koma scale bilinear",
                    &target_tex.scaled_view,
                    &self.scale_pipeline,
                    bind_group,
                    pass_timestamps(timestamps, Some(2), Some(3)),
                );
            }
            ScalePasses::Bicubic {
                intermediate_view,
                horiz_bind_group,
                vert_bind_group,
            } => {
                run_fullscreen_pass(
                    encoder,
                    "koma scale bicubic horiz",
                    intermediate_view,
                    &self.scale_pipeline,
                    horiz_bind_group,
                    pass_timestamps(timestamps, Some(2), None),
                );
                run_fullscreen_pass(
                    encoder,
                    "koma scale bicubic vert",
                    &target_tex.scaled_view,
                    &self.scale_pipeline,
                    vert_bind_group,
                    pass_timestamps(timestamps, None, Some(3)),
                );
            }
        }

        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
        run_fullscreen_pass(
            encoder,
            "koma output",
            &target_view,
            &self.output_pipeline,
            &target_tex.output_bind_group,
            pass_timestamps(timestamps, Some(4), Some(5)),
        );
        Ok(true)
    }

    #[cfg(test)]
    pub(crate) fn converted_texture(&self) -> Option<&wgpu::Texture> {
        self.source.as_ref().map(|s| &s.converted)
    }

    #[cfg(test)]
    pub(crate) fn scaled_texture(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|t| &t.scaled)
    }
}

pub(crate) fn pack_convert_uniforms(
    frame: &SourceFrame<'_>,
    info: PlaneFormat,
) -> [u8; CONVERT_SIZE] {
    let resolved = colour::resolve(&frame.colour, frame.format, frame.width, frame.height);
    let curve = match resolved.transfer {
        Transfer::Pq => Some(Curve::new(tonemap::source_peak(&frame.hdr))),
        Transfer::Hlg => Some(Curve::new(1000.0)),
        Transfer::Bt1886 | Transfer::Srgb | Transfer::Linear => None,
    };
    uniforms::convert_uniforms(&resolved, info.bits, info.chroma_shift, curve.as_ref())
}

fn uniform_entry(binding: u32, size: usize) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size as u64),
        },
        count: None,
    }
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    bind_group_layout: &wgpu::BindGroupLayout,
    wgsl: &str,
    target_format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bind_group_layout)],
        immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: target_format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn pass_timestamps(
    query_set: Option<&wgpu::QuerySet>,
    begin: Option<u32>,
    end: Option<u32>,
) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
    query_set.map(|query_set| wgpu::RenderPassTimestampWrites {
        query_set,
        beginning_of_pass_write_index: begin,
        end_of_pass_write_index: end,
    })
}

fn run_fullscreen_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target_view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    bind_group: &wgpu::BindGroup,
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target_view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[]);
    pass.draw(0..3, 0..1);
}

fn clear_black(encoder: &mut wgpu::CommandEncoder, target: &wgpu::Texture) {
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("koma clear black"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    use koma_core::{
        ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries, ColourRange,
        ColourTransfer, ContentLight, HdrMetadata, MasteringDisplay, PixelFormat,
    };

    use crate::colour::{self, Matrix};
    use crate::frame::Plane;
    use crate::testing::{
        OwnedFrame, assert_image_near, assert_pixel_near, device, format_params,
        linear_bt709_colour, make_rgba8_target, read_rgba8, reference, reference_convert_pixel,
        reference_linear, render_linear_on, render_on, rgb_to_yuv_codes,
    };

    const LINEAR_TOL: f64 = 1.0 / 1023.0;

    /// 75 % EBU colour bars (white 100 %, yellow, cyan, green, magenta, red, blue, black).
    const EBU_75_BARS: [[f64; 3]; 8] = [
        [1.0, 1.0, 1.0],
        [0.75, 0.75, 0.0],
        [0.0, 0.75, 0.75],
        [0.0, 0.75, 0.0],
        [0.75, 0.0, 0.75],
        [0.75, 0.0, 0.0],
        [0.0, 0.0, 0.75],
        [0.0, 0.0, 0.0],
    ];

    const ALL_FORMATS: [PixelFormat; 9] = [
        PixelFormat::Yuv420p,
        PixelFormat::Yuv422p,
        PixelFormat::Yuv444p,
        PixelFormat::Yuv420p10,
        PixelFormat::Yuv422p10,
        PixelFormat::Yuv444p10,
        PixelFormat::Yuv420p12,
        PixelFormat::Yuv422p12,
        PixelFormat::Yuv444p12,
    ];

    fn make_ebu_bars(
        format: PixelFormat,
        matrix: Matrix,
        full_range: bool,
        extra_stride: usize,
    ) -> OwnedFrame {
        let (bits, shift) = format_params(format);
        let width = 32_u32;
        let height = 8_u32;
        let colour = linear_bt709_colour(matrix, full_range);
        let mut frame = OwnedFrame::new(format, width, height, colour, extra_stride);
        let codes: [[u16; 3]; 8] =
            EBU_75_BARS.map(|rgb| rgb_to_yuv_codes(rgb, matrix, full_range, bits));

        for y in 0..height {
            for x in 0..width {
                let bar = (x / 4) as usize;
                frame.set_sample(0, x, y, codes[bar][0]);
            }
        }
        let cw = width.div_ceil(1 << shift.0);
        let ch = height.div_ceil(1 << shift.1);
        for cy in 0..ch {
            for cx in 0..cw {
                let luma_x = cx << shift.0;
                let bar = (luma_x / 4) as usize;
                frame.set_sample(1, cx, cy, codes[bar][1]);
                frame.set_sample(2, cx, cy, codes[bar][2]);
            }
        }
        frame
    }

    #[test]
    fn convert_colour_bars_match_reference_across_every_matrix_range_depth_and_subsampling() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);

        for matrix in [Matrix::Bt601, Matrix::Bt709, Matrix::Bt2020] {
            for full_range in [false, true] {
                for format in ALL_FORMATS {
                    // Use a padded stride on full-range runs to exercise non-tight bytes_per_row.
                    let extra_stride = if full_range { 16 } else { 0 };
                    let owned = make_ebu_bars(format, matrix, full_range, extra_stride);
                    let source = owned.as_source();
                    let actual = render_linear_on(&mut renderer, &source);
                    let expected = reference_linear(&source);
                    assert_eq!(actual.len(), expected.len());
                    for (idx, (&gpu, &cpu)) in actual.iter().zip(&expected).enumerate() {
                        assert_pixel_near(
                            gpu,
                            cpu,
                            LINEAR_TOL,
                            &format!("{matrix:?} full={full_range} {format:?} px {idx}"),
                        );
                    }
                }
            }
        }
    }

    fn assert_chroma_siting(renderer: &mut Renderer) {
        for location in [
            ChromaLocation::Left,
            ChromaLocation::Centre,
            ChromaLocation::TopLeft,
            ChromaLocation::Bottom,
        ] {
            let mut colour = linear_bt709_colour(Matrix::Bt709, false);
            colour.chroma = location;
            let mut owned = OwnedFrame::new(PixelFormat::Yuv420p, 16, 8, colour, 0);
            owned.fill_plane(0, 126);
            owned.fill_plane(1, 128);
            owned.fill_plane(2, 128);
            for cy in 0..4 {
                owned.set_sample(2, 2, cy, 184);
            }
            if matches!(location, ChromaLocation::TopLeft | ChromaLocation::Bottom) {
                for cx in 0..8 {
                    owned.set_sample(1, cx, 1, 184);
                }
            }
            let source = owned.as_source();
            let actual = render_linear_on(renderer, &source);
            let expected = reference_linear(&source);
            for (idx, (&gpu, &cpu)) in actual.iter().zip(&expected).enumerate() {
                assert_pixel_near(gpu, cpu, LINEAR_TOL, &format!("{location:?} px {idx}"));
            }
            let row0 = &actual[..16];
            match location {
                ChromaLocation::Left => {
                    assert!(
                        row0[4][0] > row0[3][0] + 0.15,
                        "Left must peak at luma col 4"
                    );
                    assert!(
                        row0[4][0] > row0[5][0] + 0.15,
                        "Left must peak at luma col 4"
                    );
                    assert!(
                        f64::from((row0[3][0] - row0[5][0]).abs()) < LINEAR_TOL,
                        "Left impulse must be symmetric around col 4"
                    );
                }
                ChromaLocation::Centre => {
                    assert!(
                        f64::from((row0[4][0] - row0[5][0]).abs()) < LINEAR_TOL,
                        "Centre impulse must tie at luma cols 4 and 5"
                    );
                    assert!(row0[4][0] > row0[3][0] + 0.15);
                    assert!(row0[5][0] > row0[6][0] + 0.15);
                }
                ChromaLocation::TopLeft => {
                    let b = |y: usize| actual[y * 16][2];
                    assert!(b(2) > b(1) + 0.15 && b(2) > b(3) + 0.15);
                }
                _ => {
                    let b = |y: usize| actual[y * 16][2];
                    assert!(b(3) > b(2) + 0.15 && b(3) > b(4) + 0.15);
                }
            }
        }
    }

    fn assert_odd_and_single_row(renderer: &mut Renderer) {
        let colour = linear_bt709_colour(Matrix::Bt709, false);
        let mut owned = OwnedFrame::new(PixelFormat::Yuv420p, 1919, 1079, colour, 32);
        owned.fill_plane(0, 64);
        owned.fill_plane(1, 128);
        owned.fill_plane(2, 128);
        let cyan = rgb_to_yuv_codes([0.0, 0.75, 0.75], Matrix::Bt709, false, 8);
        let yellow = rgb_to_yuv_codes([0.75, 0.75, 0.0], Matrix::Bt709, false, 8);
        for y in 0..1079 {
            owned.set_sample(0, 1918, y, cyan[0]);
        }
        for x in 0..1919 {
            owned.set_sample(0, x, 1078, yellow[0]);
        }
        for cy in 0..540 {
            owned.set_sample(1, 959, cy, cyan[1]);
            owned.set_sample(2, 959, cy, cyan[2]);
        }
        for cx in 0..960 {
            owned.set_sample(1, cx, 539, yellow[1]);
            owned.set_sample(2, cx, 539, yellow[2]);
        }

        let source = owned.as_source();
        let resolved = colour::resolve(&source.colour, source.format, source.width, source.height);
        let actual = render_linear_on(renderer, &source);
        for y in 0..1079 {
            let gpu = actual[(y * 1919 + 1918) as usize];
            let cpu = reference_convert_pixel(&source, &resolved, 1918, y);
            assert_pixel_near(gpu, cpu, LINEAR_TOL, &format!("odd last col y={y}"));
        }
        for x in 0..1919 {
            let gpu = actual[(1078 * 1919 + x) as usize];
            let cpu = reference_convert_pixel(&source, &resolved, x, 1078);
            assert_pixel_near(gpu, cpu, LINEAR_TOL, &format!("odd last row x={x}"));
        }
        assert_pixel_near(
            actual[0],
            reference_convert_pixel(&source, &resolved, 0, 0),
            LINEAR_TOL,
            "odd origin",
        );

        let codes = rgb_to_yuv_codes([0.5, 0.25, 0.75], Matrix::Bt709, false, 8);
        let bytes = codes.map(|c| [u8::try_from(c).unwrap()]);
        let tiny_src = SourceFrame {
            format: PixelFormat::Yuv420p,
            width: 1,
            height: 1,
            planes: [
                Plane {
                    data: &bytes[0],
                    stride: usize::MAX,
                },
                Plane {
                    data: &bytes[1],
                    stride: usize::MAX,
                },
                Plane {
                    data: &bytes[2],
                    stride: usize::MAX,
                },
            ],
            sample_aspect: (1, 1),
            colour,
            hdr: HdrMetadata::default(),
        };
        let tiny_gpu = render_linear_on(renderer, &tiny_src);
        let tiny_ref = reference_linear(&tiny_src);
        assert_pixel_near(tiny_gpu[0], tiny_ref[0], LINEAR_TOL, "1x1");
    }

    fn assert_mid_stream_resize(renderer: &mut Renderer) {
        let colour = linear_bt709_colour(Matrix::Bt709, false);
        let steps = [
            (1920_u32, 1080_u32, PixelFormat::Yuv420p, [0.75, 0.1, 0.1]),
            (1920, 1080, PixelFormat::Yuv420p, [0.2, 0.2, 0.75]),
            (720, 576, PixelFormat::Yuv420p, [0.1, 0.75, 0.1]),
            (720, 576, PixelFormat::Yuv420p10, [0.75, 0.2, 0.75]),
            (1920, 1080, PixelFormat::Yuv420p, [0.75, 0.75, 0.1]),
        ];
        let mut prev_texture: Option<wgpu::Texture> = None;
        let mut prev_key: Option<(u32, u32, PixelFormat)> = None;
        for (step_idx, (w, h, format, rgb)) in steps.into_iter().enumerate() {
            let (bits, _) = format_params(format);
            let codes = rgb_to_yuv_codes(rgb, Matrix::Bt709, false, bits);
            let mut owned = OwnedFrame::new(format, w, h, colour, 0);
            for (plane, code) in codes.into_iter().enumerate() {
                owned.fill_plane(plane, code);
            }
            let source = owned.as_source();
            let resolved = colour::resolve(&source.colour, source.format, w, h);
            let actual = render_linear_on(renderer, &source);
            let tex = renderer
                .converted_texture()
                .expect("converted texture exists after upload")
                .clone();
            if let (Some(prev_tex), Some(prev)) = (&prev_texture, prev_key) {
                if prev == (w, h, format) {
                    assert_eq!(
                        &tex, prev_tex,
                        "step {step_idx}: same size/format must reuse pooled textures"
                    );
                } else {
                    assert_ne!(
                        &tex, prev_tex,
                        "step {step_idx}: size or format change must rebuild pooled textures"
                    );
                }
            }
            prev_texture = Some(tex);
            prev_key = Some((w, h, format));
            let expected = reference_convert_pixel(&source, &resolved, w / 2, h / 2);
            for &(x, y) in &[
                (0, 0),
                (w - 1, 0),
                (0, h - 1),
                (w - 1, h - 1),
                (w / 2, h / 2),
            ] {
                assert_pixel_near(
                    actual[(y * w + x) as usize],
                    expected,
                    LINEAR_TOL,
                    &format!("resize step {step_idx} ({w}x{h}) at ({x},{y})"),
                );
            }
        }
    }

    fn draw_into(
        renderer: &mut Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::Texture,
        output: Output,
    ) -> Result<(), RenderError> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.draw(device, &mut encoder, target, output)?;
        queue.submit([encoder.finish()]);
        Ok(())
    }

    fn assert_clear_and_errors(device: &wgpu::Device, queue: &wgpu::Queue) {
        let mut fresh = Renderer::new(device);
        let target = make_rgba8_target(device, 8, 8);
        let output = Output {
            scaler: Scaler::Bilinear,
            encoding: Encoding::Srgb8,
        };

        draw_into(&mut fresh, device, queue, &target, output).unwrap();
        for px in read_rgba8(device, queue, &target) {
            assert_eq!(px, [0, 0, 0, 255], "before upload must clear to black");
        }

        let colour = linear_bt709_colour(Matrix::Bt709, true);
        let white = rgb_to_yuv_codes([1.0, 1.0, 1.0], Matrix::Bt709, true, 8);
        let mut bright = OwnedFrame::new(PixelFormat::Yuv420p, 8, 8, colour, 0);
        for (plane, code) in white.into_iter().enumerate() {
            bright.fill_plane(plane, code);
        }
        fresh.upload(device, queue, &bright.as_source()).unwrap();
        draw_into(&mut fresh, device, queue, &target, output).unwrap();
        let px0 = read_rgba8(device, queue, &target)[0];
        assert!(
            px0[0] >= 254 && px0[1] >= 254 && px0[2] >= 254 && px0[3] == 255,
            "bright before Other: {px0:?}"
        );

        let other = SourceFrame {
            format: PixelFormat::Other,
            width: 8,
            height: 8,
            planes: [Plane {
                data: &[],
                stride: 0,
            }; 3],
            sample_aspect: (1, 1),
            colour: ColourDescription::default(),
            hdr: HdrMetadata::default(),
        };
        assert_eq!(
            fresh.upload(device, queue, &other),
            Err(RenderError::UnsupportedFormat)
        );
        draw_into(&mut fresh, device, queue, &target, output).unwrap();
        for px in read_rgba8(device, queue, &target) {
            assert_eq!(px, [0, 0, 0, 255], "after Other must clear to black");
        }

        fresh.upload(device, queue, &bright.as_source()).unwrap();
        draw_into(&mut fresh, device, queue, &target, output).unwrap();
        let recovered = read_rgba8(device, queue, &target)[0];
        assert!(
            recovered[0] >= 254 && recovered[1] >= 254 && recovered[2] >= 254,
            "recovered after Other: {recovered:?}"
        );

        let mut broken = bright.as_source();
        broken.planes[1].data = &[];
        assert_eq!(
            fresh.upload(device, queue, &broken),
            Err(RenderError::PlaneMismatch { plane: 1 })
        );
        draw_into(&mut fresh, device, queue, &target, output).unwrap();
        for px in read_rgba8(device, queue, &target) {
            assert_eq!(
                px,
                [0, 0, 0, 255],
                "after PlaneMismatch must clear to black"
            );
        }

        let wrong_target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wrong format"),
            size: wgpu::Extent3d {
                width: 8,
                height: 8,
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
            draw_into(&mut fresh, device, queue, &wrong_target, output),
            Err(RenderError::UnsupportedFormat)
        );
    }

    #[test]
    fn convert_chroma_siting_odd_size_resize_and_errors() {
        let (device, queue) = device();
        let mut renderer = Renderer::new(device);
        assert_chroma_siting(&mut renderer);
        assert_odd_and_single_row(&mut renderer);
        assert_mid_stream_resize(&mut renderer);
        assert_clear_and_errors(device, queue);
    }

    fn run_transfer_ramp(
        renderer: &mut Renderer,
        transfer: ColourTransfer,
        primaries: ColourPrimaries,
        matrix: Matrix,
        hdr: HdrMetadata,
        label: &str,
    ) -> Vec<[f32; 4]> {
        let colour = ColourDescription {
            matrix: if matrix == Matrix::Bt2020 {
                ColourMatrix::Bt2020Ncl
            } else {
                ColourMatrix::Bt709
            },
            range: ColourRange::Full,
            primaries,
            transfer,
            chroma: ChromaLocation::Centre,
        };
        let mut owned = OwnedFrame::new(PixelFormat::Yuv444p10, 64, 2, colour, 0);
        owned.hdr = hdr;
        for step in 0..64_u32 {
            let v = f64::from(step) / 63.0;
            let codes = rgb_to_yuv_codes([v, v, v], matrix, true, 10);
            for y in 0..2 {
                for (plane, code) in codes.into_iter().enumerate() {
                    owned.set_sample(plane, step, y, code);
                }
            }
        }
        let source = owned.as_source();
        let actual = render_linear_on(renderer, &source);
        let expected = reference_linear(&source);
        for (idx, (&gpu, &cpu)) in actual.iter().zip(&expected).enumerate() {
            assert_pixel_near(gpu, cpu, LINEAR_TOL, &format!("{label} px {idx}"));
        }
        actual
    }

    fn assert_transfer_ramps(renderer: &mut Renderer) {
        for (transfer, label) in [
            (ColourTransfer::Bt709, "bt1886"),
            (ColourTransfer::Srgb, "srgb"),
            (ColourTransfer::Linear, "linear"),
        ] {
            run_transfer_ramp(
                renderer,
                transfer,
                ColourPrimaries::Bt709,
                Matrix::Bt709,
                HdrMetadata::default(),
                label,
            );
        }
        let peak_1000 = HdrMetadata {
            content_light: Some(ContentLight {
                max_cll: 1000,
                max_fall: 400,
            }),
            mastering: None,
        };
        let pq_1000 = run_transfer_ramp(
            renderer,
            ColourTransfer::Pq,
            ColourPrimaries::Bt2020,
            Matrix::Bt2020,
            peak_1000,
            "pq-1000",
        );
        let peak_4000 = HdrMetadata {
            content_light: None,
            mastering: Some(MasteringDisplay {
                max_nits: 4000.0,
                ..MasteringDisplay::default()
            }),
        };
        let pq_4000 = run_transfer_ramp(
            renderer,
            ColourTransfer::Pq,
            ColourPrimaries::Bt2020,
            Matrix::Bt2020,
            peak_4000,
            "pq-4000",
        );
        // Near 1000 cd/m² (step 47 ≈ 0.746 PQ ≈ 960 cd/m²), a 1000-nit peak nears 1.0 while 4000-nit keeps headroom.
        assert!(pq_1000[47][0] > pq_4000[47][0] + 0.01);

        // Non-compressing PQ source (peak 100 cd/m² <= SDR_PEAK_NITS) exercises the compresses == 0 branch.
        let low_peak = HdrMetadata {
            content_light: Some(ContentLight {
                max_cll: 100,
                max_fall: 50,
            }),
            mastering: None,
        };
        run_transfer_ramp(
            renderer,
            ColourTransfer::Pq,
            ColourPrimaries::Bt2020,
            Matrix::Bt2020,
            low_peak,
            "pq-100",
        );
        run_transfer_ramp(
            renderer,
            ColourTransfer::Hlg,
            ColourPrimaries::Bt2020,
            Matrix::Bt2020,
            HdrMetadata::default(),
            "hlg",
        );
    }

    fn assert_gamut_soft_clip_and_dci_p3(renderer: &mut Renderer) {
        let bt2020_colour = ColourDescription {
            matrix: ColourMatrix::Bt2020Ncl,
            range: ColourRange::Full,
            primaries: ColourPrimaries::Bt2020,
            transfer: ColourTransfer::Linear,
            chroma: ChromaLocation::Centre,
        };
        let mut bt2020_frame = OwnedFrame::new(PixelFormat::Yuv444p10, 5, 1, bt2020_colour, 0);
        let swatches = [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0],
        ];
        for (x, rgb) in swatches.into_iter().enumerate() {
            let codes = rgb_to_yuv_codes(rgb, Matrix::Bt2020, true, 10);
            for (plane, code) in codes.into_iter().enumerate() {
                bt2020_frame.set_sample(plane, u32::try_from(x).unwrap(), 0, code);
            }
        }
        let bt2020_src = bt2020_frame.as_source();
        let bt2020_gpu = render_linear_on(renderer, &bt2020_src);
        let bt2020_ref = reference_linear(&bt2020_src);
        for (x, (&gpu, &cpu)) in bt2020_gpu.iter().zip(&bt2020_ref).enumerate() {
            assert_pixel_near(gpu, cpu, LINEAR_TOL, &format!("bt2020 swatch {x}"));
            for (c, &value) in gpu.iter().enumerate().take(3) {
                assert!(
                    (0.0..=1.0).contains(&value),
                    "swatch {x} ch {c} out of [0,1]: {value}"
                );
            }
        }

        let dci_p3_colour = ColourDescription {
            matrix: ColourMatrix::Bt709,
            range: ColourRange::Full,
            primaries: ColourPrimaries::DciP3,
            transfer: ColourTransfer::Linear,
            chroma: ChromaLocation::Centre,
        };
        let mut dci_frame = OwnedFrame::new(PixelFormat::Yuv444p10, 2, 1, dci_p3_colour, 0);
        for (x, rgb) in [[1.0, 1.0, 1.0], [0.5, 0.5, 0.5]].into_iter().enumerate() {
            let codes = rgb_to_yuv_codes(rgb, Matrix::Bt709, true, 10);
            for (plane, code) in codes.into_iter().enumerate() {
                dci_frame.set_sample(plane, u32::try_from(x).unwrap(), 0, code);
            }
        }
        let dci_src = dci_frame.as_source();
        let dci_gpu = render_linear_on(renderer, &dci_src);
        assert_pixel_near(dci_gpu[0], [1.0, 1.0, 1.0, 1.0], LINEAR_TOL, "dci-p3 white");
        assert_pixel_near(dci_gpu[1], [0.5, 0.5, 0.5, 1.0], LINEAR_TOL, "dci-p3 grey");
    }

    #[test]
    fn convert_transfers_tonemap_and_gamut_match_reference() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        assert_transfer_ramps(&mut renderer);
        assert_gamut_soft_clip_and_dci_p3(&mut renderer);
    }

    fn make_zone_plate(width: u32, height: u32) -> OwnedFrame {
        let colour = ColourDescription {
            matrix: ColourMatrix::Bt709,
            range: ColourRange::Full,
            primaries: ColourPrimaries::Bt709,
            transfer: ColourTransfer::Srgb,
            chroma: ChromaLocation::Centre,
        };
        let mut frame = OwnedFrame::new(PixelFormat::Yuv444p10, width, height, colour, 0);
        let cx = f64::from(width) * 0.5;
        let cy = f64::from(height) * 0.5;
        for y in 0..height {
            for x in 0..width {
                let dx = f64::from(x) - cx;
                let dy = f64::from(y) - cy;
                let r2 = dx * dx + dy * dy;
                let red = 0.5 + 0.45 * (0.045 * r2).cos();
                let green = 0.5 + 0.45 * (0.035 * r2 + 1.0).sin();
                let blue = 0.5 + 0.45 * (0.025 * r2 + 2.0).cos();
                let codes = rgb_to_yuv_codes([red, green, blue], Matrix::Bt709, true, 10);
                for (plane, code) in codes.into_iter().enumerate() {
                    frame.set_sample(plane, x, y, code);
                }
            }
        }
        frame
    }

    fn assert_zone_plate_scaling(renderer: &mut Renderer) {
        let plate = make_zone_plate(64, 48);
        let source = plate.as_source();
        for &(tw, th, label) in &[(96_u32, 72_u32, "up-1.5x"), (38, 29, "down-0.6x")] {
            let mut outputs = Vec::new();
            for scaler in [Scaler::Bilinear, Scaler::Bicubic] {
                let out_cfg = Output {
                    scaler,
                    encoding: Encoding::Srgb8,
                };
                let gpu = render_on(renderer, &source, (tw, th), out_cfg);
                let cpu = reference(&source, (tw, th), out_cfg);
                assert_image_near(&gpu, &cpu, &format!("zone {label} {scaler:?}"));
                outputs.push(gpu);
            }
            let diffs = outputs[0]
                .iter()
                .zip(&outputs[1])
                .filter(|(a, b)| a[0].abs_diff(b[0]) >= 2)
                .count();
            assert!(diffs > 10, "zone {label}: bilinear and bicubic must differ");
        }

        for scaler in [Scaler::Bilinear, Scaler::Bicubic] {
            let out_cfg = Output {
                scaler,
                encoding: Encoding::Srgb8,
            };
            let gpu = render_on(renderer, &source, (1, 1), out_cfg);
            let cpu = reference(&source, (1, 1), out_cfg);
            assert_eq!(gpu.len(), 1);
            assert_eq!(gpu[0][3], 255);
            for c in 0..3 {
                let err = gpu[0][c].abs_diff(cpu[0][c]);
                assert!(err <= 1, "1x1 {scaler:?} ch {c}: err {err} > 1");
            }
        }
    }

    fn assert_letterbox_and_anamorphic(renderer: &mut Renderer) {
        let colour = ColourDescription {
            matrix: ColourMatrix::Bt709,
            range: ColourRange::Full,
            primaries: ColourPrimaries::Bt709,
            transfer: ColourTransfer::Srgb,
            chroma: ChromaLocation::Left,
        };
        let codes = rgb_to_yuv_codes([0.6, 0.4, 0.8], Matrix::Bt709, true, 8);
        let mut hd = OwnedFrame::new(PixelFormat::Yuv420p, 1920, 1080, colour, 0);
        for (plane, code) in codes.into_iter().enumerate() {
            hd.fill_plane(plane, code);
        }
        let out_cfg = Output {
            scaler: Scaler::Bicubic,
            encoding: Encoding::Srgb8,
        };
        let pixels = render_on(renderer, &hd.as_source(), (2560, 1600), out_cfg);
        for y in (0..80_usize).chain(1520..1600) {
            let row = &pixels[y * 2560..(y + 1) * 2560];
            assert!(
                row.iter().all(|&p| p == [0, 0, 0, 255]),
                "bar row {y} must be solid opaque black"
            );
        }
        for y in [80_usize, 800, 1519] {
            let p = pixels[y * 2560 + 1280];
            assert!(p[0].abs_diff(153) <= 2 && p[1].abs_diff(102) <= 2 && p[2].abs_diff(204) <= 2);
            assert_eq!(p[3], 255);
        }

        let mut anamorphic = OwnedFrame::new(PixelFormat::Yuv444p, 32, 32, colour, 0);
        anamorphic.sample_aspect = (2, 1);
        for (plane, code) in codes.into_iter().enumerate() {
            anamorphic.fill_plane(plane, code);
        }
        let src = anamorphic.as_source();
        let gpu = render_on(renderer, &src, (32, 32), out_cfg);
        let cpu = reference(&src, (32, 32), out_cfg);
        assert_image_near(&gpu, &cpu, "anamorphic 2:1");
        assert_eq!(gpu[7 * 32 + 16], [0, 0, 0, 255]);
        assert!(gpu[8 * 32 + 16][0] > 140);

        let mut pillar = OwnedFrame::new(PixelFormat::Yuv444p, 32, 24, colour, 0);
        for (plane, code) in codes.into_iter().enumerate() {
            pillar.fill_plane(plane, code);
        }
        let pillar_src = pillar.as_source();
        for scaler in [Scaler::Bilinear, Scaler::Bicubic] {
            let cfg = Output {
                scaler,
                encoding: Encoding::Srgb8,
            };
            let actual = render_on(renderer, &pillar_src, (64, 24), cfg);
            let expected = reference(&pillar_src, (64, 24), cfg);
            assert_image_near(&actual, &expected, &format!("pillarbox {scaler:?}"));
            for y in 0..24_usize {
                for x in (0..16_usize).chain(48..64) {
                    assert_eq!(
                        actual[y * 64 + x],
                        [0, 0, 0, 255],
                        "pillarbox {scaler:?} bar ({x}, {y}) must be opaque black"
                    );
                }
                assert!(actual[y * 64 + 32][0] > 140);
            }
        }
    }

    fn assert_no_banding_on_ten_bit_ramp(renderer: &mut Renderer) {
        // Linear 0..1 compresses into ~17 px per 8-bit code near white (fails <= 12 without dither);
        // sRGB 0..1 checks the full curve uniformly.
        for (transfer, label) in [
            (ColourTransfer::Srgb, "srgb"),
            (ColourTransfer::Linear, "linear"),
        ] {
            let colour = ColourDescription {
                matrix: ColourMatrix::Bt709,
                range: ColourRange::Full,
                primaries: ColourPrimaries::Bt709,
                transfer,
                chroma: ChromaLocation::Centre,
            };
            let mut ramp = OwnedFrame::new(PixelFormat::Yuv444p10, 1920, 4, colour, 0);
            for x in 0..1920_u32 {
                let v = f64::from(x) / 1919.0;
                let codes = rgb_to_yuv_codes([v, v, v], Matrix::Bt709, true, 10);
                for y in 0..4 {
                    for (plane, code) in codes.into_iter().enumerate() {
                        ramp.set_sample(plane, x, y, code);
                    }
                }
            }
            let pixels = render_on(
                renderer,
                &ramp.as_source(),
                (1920, 4),
                Output {
                    scaler: Scaler::Bilinear,
                    encoding: Encoding::Srgb8,
                },
            );
            for y in 0..4_usize {
                let row = &pixels[y * 1920..(y + 1) * 1920];
                let mut run = 1_usize;
                let mut max_run = 1_usize;
                for pair in row.windows(2) {
                    if pair[0][0] == pair[1][0] {
                        run += 1;
                        max_run = max_run.max(run);
                    } else {
                        run = 1;
                    }
                }
                assert!(
                    max_run <= 12,
                    "10-bit {label} ramp row {y} has a run of {max_run} (> 12)"
                );
            }
        }
    }

    fn assert_target_pool_reuse(device: &wgpu::Device, queue: &wgpu::Queue) {
        let mut renderer = Renderer::new(device);
        let colour = linear_bt709_colour(Matrix::Bt709, true);
        let white = rgb_to_yuv_codes([0.8, 0.8, 0.8], Matrix::Bt709, true, 8);
        let mut f8 = OwnedFrame::new(PixelFormat::Yuv420p, 16, 16, colour, 0);
        for (p, code) in white.into_iter().enumerate() {
            f8.fill_plane(p, code);
        }
        renderer.upload(device, queue, &f8.as_source()).unwrap();

        let target16 = make_rgba8_target(device, 16, 16);
        let bilinear = Output {
            scaler: Scaler::Bilinear,
            encoding: Encoding::Srgb8,
        };
        let bicubic = Output {
            scaler: Scaler::Bicubic,
            encoding: Encoding::Srgb8,
        };

        draw_into(&mut renderer, device, queue, &target16, bilinear).unwrap();
        let tex_first = renderer.scaled_texture().unwrap().clone();
        draw_into(&mut renderer, device, queue, &target16, bilinear).unwrap();
        assert_eq!(
            renderer.scaled_texture().unwrap(),
            &tex_first,
            "unchanged target and scaler must reuse scaled texture"
        );

        draw_into(&mut renderer, device, queue, &target16, bicubic).unwrap();
        let tex_bicubic = renderer.scaled_texture().unwrap().clone();
        assert_ne!(&tex_bicubic, &tex_first);

        let target32 = make_rgba8_target(device, 32, 32);
        draw_into(&mut renderer, device, queue, &target32, bicubic).unwrap();
        let tex_resized = renderer.scaled_texture().unwrap().clone();
        assert_ne!(&tex_resized, &tex_bicubic);

        let green10 = rgb_to_yuv_codes([0.1, 0.9, 0.1], Matrix::Bt709, true, 10);
        let mut f10 = OwnedFrame::new(PixelFormat::Yuv420p10, 16, 16, colour, 0);
        for (p, code) in green10.into_iter().enumerate() {
            f10.fill_plane(p, code);
        }
        renderer.upload(device, queue, &f10.as_source()).unwrap();
        draw_into(&mut renderer, device, queue, &target32, bicubic).unwrap();
        assert_ne!(renderer.scaled_texture().unwrap(), &tex_resized);
        let px = read_rgba8(device, queue, &target32)[16 * 32 + 16];
        assert!(px[1] > px[0] + 100 && px[1] > px[2] + 100, "got {px:?}");
    }

    #[cfg(not(target_os = "macos"))]
    fn read_timestamps(device: &wgpu::Device, readback: &wgpu::Buffer) -> [u64; 6] {
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        rx.recv().unwrap().unwrap();
        let raw = slice.get_mapped_range().unwrap();
        let stamps =
            std::array::from_fn(|i| u64::from_le_bytes(raw[i * 8..i * 8 + 8].try_into().unwrap()));
        drop(raw);
        readback.unmap();
        stamps
    }

    #[cfg(not(target_os = "macos"))]
    fn assert_pass_stamps(scaler: Scaler, stamps: [u64; 6], sentinel: u64) {
        for (pass, [start, end]) in [
            ("convert", [stamps[0], stamps[1]]),
            ("scale", [stamps[2], stamps[3]]),
            ("output", [stamps[4], stamps[5]]),
        ] {
            assert!(
                start != sentinel && end != sentinel,
                "{scaler:?} {pass} timestamps were not resolved: {stamps:?}"
            );
            assert!(
                start == u64::MAX || end == u64::MAX || end >= start,
                "{scaler:?} {pass} timestamps non-monotonic: {stamps:?}"
            );
        }
    }

    fn assert_draw_timed_wiring(device: &wgpu::Device, queue: &wgpu::Queue) {
        let mut renderer = Renderer::new(device);
        let target = make_rgba8_target(device, 96, 72);
        // Occlusion queries need no optional GPU features, so this wiring check runs on every
        // adapter including macOS CI's paravirtual Metal device (which lacks TIMESTAMP_QUERY).
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("test pass wiring query set"),
            ty: wgpu::QueryType::Occlusion,
            count: TIMESTAMP_COUNT,
        });
        assert!(pass_timestamps(None, Some(0), Some(1)).is_none());
        let wired = pass_timestamps(Some(&query_set), Some(2), Some(3))
            .expect("Some query_set must wire pass timestamps");
        assert_eq!(wired.beginning_of_pass_write_index, Some(2));
        assert_eq!(wired.end_of_pass_write_index, Some(3));

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let timed_empty = renderer
            .draw_timed(
                device,
                &mut encoder,
                &target,
                Output {
                    scaler: Scaler::Bilinear,
                    encoding: Encoding::Srgb8,
                },
                &query_set,
            )
            .unwrap();
        assert!(
            !timed_empty,
            "draw_timed with no active frame must report no timestamps written"
        );
        queue.submit([encoder.finish()]);
        let black = read_rgba8(device, queue, &target);
        assert!(black.iter().all(|&p| p == [0, 0, 0, 255]));
    }

    #[cfg(not(target_os = "macos"))]
    fn assert_draw_timed_gpu_queries(device: &wgpu::Device, queue: &wgpu::Queue) {
        const SENTINEL: u64 = 0x5A5A_5A5A_5A5A_5A5A;

        assert!(
            device.features().contains(wgpu::Features::TIMESTAMP_QUERY),
            "test device must support TIMESTAMP_QUERY"
        );
        let mut renderer = Renderer::new(device);
        let target = make_rgba8_target(device, 96, 72);
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("test pass timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: TIMESTAMP_COUNT,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test timestamp resolve"),
            size: u64::from(TIMESTAMP_COUNT) * 8,
            usage: wgpu::BufferUsages::QUERY_RESOLVE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test timestamp readback"),
            size: u64::from(TIMESTAMP_COUNT) * 8,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let plate = make_zone_plate(64, 48);
        renderer.upload(device, queue, &plate.as_source()).unwrap();
        let sentinel_bytes: Vec<u8> = [SENTINEL; TIMESTAMP_COUNT as usize]
            .into_iter()
            .flat_map(u64::to_le_bytes)
            .collect();

        for scaler in [Scaler::Bilinear, Scaler::Bicubic] {
            queue.write_buffer(&resolve, 0, &sentinel_bytes);
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let timed = renderer
                .draw_timed(
                    device,
                    &mut encoder,
                    &target,
                    Output {
                        scaler,
                        encoding: Encoding::Srgb8,
                    },
                    &query_set,
                )
                .unwrap();
            assert!(
                timed,
                "draw_timed with an active frame must write timestamps"
            );
            encoder.resolve_query_set(&query_set, 0..TIMESTAMP_COUNT, &resolve, 0);
            encoder.copy_buffer_to_buffer(
                &resolve,
                0,
                &readback,
                0,
                u64::from(TIMESTAMP_COUNT) * 8,
            );
            queue.submit([encoder.finish()]);
            assert_pass_stamps(scaler, read_timestamps(device, &readback), SENTINEL);
        }
    }

    #[test]
    fn scale_letterbox_dither_and_target_reuse() {
        let (device, queue) = device();
        let mut renderer = Renderer::new(device);
        assert_zone_plate_scaling(&mut renderer);
        assert_letterbox_and_anamorphic(&mut renderer);
        assert_no_banding_on_ten_bit_ramp(&mut renderer);
        assert_target_pool_reuse(device, queue);
        assert_draw_timed_wiring(device, queue);
        #[cfg(not(target_os = "macos"))]
        assert_draw_timed_gpu_queries(device, queue);
    }
}
