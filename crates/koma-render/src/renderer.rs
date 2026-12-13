//! GPU video renderer: converts planar YUV frames to linear BT.709, scales with letterboxing, and encodes for the
//! target texture (step 5 design, sections 5.3 and 5.4).

use std::num::NonZeroU64;

use crate::colour::{self, Transfer};
use crate::frame::{RenderError, SourceFrame};
use crate::textures::{ActiveFrame, PlaneFormat, SourceKey, SourceTextures, stride_bytes};
use crate::tonemap::{self, Curve};
use crate::uniforms::{self, CONVERT_SIZE};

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

/// Owns the GPU pipelines, uniform buffers, and pooled textures for rendering video frames.
pub struct Renderer {
    convert_pipeline: wgpu::RenderPipeline,
    convert_layout: wgpu::BindGroupLayout,
    convert_uniforms: wgpu::Buffer,
    source: Option<SourceTextures>,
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
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(CONVERT_SIZE as u64),
                    },
                    count: None,
                },
                uint_texture_entry(1),
                uint_texture_entry(2),
                uint_texture_entry(3),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("koma convert pipeline layout"),
            bind_group_layouts: &[Some(&convert_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("koma convert shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/convert.wgsl").into()),
        });
        let convert_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("koma convert pipeline"),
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
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        Self {
            convert_pipeline,
            convert_layout,
            convert_uniforms,
            source: None,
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

        let resolved = colour::resolve(&frame.colour, frame.format, frame.width, frame.height);
        let curve = match resolved.transfer {
            Transfer::Pq => Some(Curve::new(tonemap::source_peak(&frame.hdr))),
            Transfer::Hlg => Some(Curve::new(1000.0)),
            Transfer::Bt1886 | Transfer::Srgb | Transfer::Linear => None,
        };
        let bytes =
            uniforms::convert_uniforms(&resolved, info.bits, info.chroma_shift, curve.as_ref());
        queue.write_buffer(&self.convert_uniforms, 0, &bytes);
        textures.active = Some(ActiveFrame {
            width: frame.width,
            height: frame.height,
        });
        Ok(())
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
        let _ = (device, output);
        if target.format() != wgpu::TextureFormat::Rgba16Float {
            return Err(RenderError::UnsupportedFormat);
        }
        let Some((source, frame)) = self
            .source
            .as_ref()
            .and_then(|source| source.active.map(|active| (source, active)))
        else {
            clear_black(encoder, target);
            return Ok(());
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("koma convert"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &source.converted_view,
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
            pass.set_pipeline(&self.convert_pipeline);
            pass.set_bind_group(0, &source.convert_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_texture(
            source.converted.as_image_copy(),
            target.as_image_copy(),
            wgpu::Extent3d {
                width: frame.width,
                height: frame.height,
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn converted_texture(&self) -> Option<&wgpu::Texture> {
        self.source.as_ref().map(|s| &s.converted)
    }
}

fn uint_texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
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
        OwnedFrame, assert_pixel_near, device, format_params, linear_bt709_colour,
        make_rgba16f_target, read_rgba16f, reference_convert_pixel, reference_linear,
        render_linear_on, rgb_to_yuv_codes,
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
        let target = make_rgba16f_target(device, 8, 8);
        let output = Output {
            scaler: Scaler::Bilinear,
            encoding: Encoding::Srgb8,
        };

        draw_into(&mut fresh, device, queue, &target, output).unwrap();
        for px in read_rgba16f(device, queue, &target) {
            assert_pixel_near(px, [0.0, 0.0, 0.0, 1.0], 0.0, "before upload");
        }

        let colour = linear_bt709_colour(Matrix::Bt709, true);
        let white = rgb_to_yuv_codes([1.0, 1.0, 1.0], Matrix::Bt709, true, 8);
        let mut bright = OwnedFrame::new(PixelFormat::Yuv420p, 8, 8, colour, 0);
        for (plane, code) in white.into_iter().enumerate() {
            bright.fill_plane(plane, code);
        }
        fresh.upload(device, queue, &bright.as_source()).unwrap();
        draw_into(&mut fresh, device, queue, &target, output).unwrap();
        assert_pixel_near(
            read_rgba16f(device, queue, &target)[0],
            [1.0, 1.0, 1.0, 1.0],
            LINEAR_TOL,
            "bright before Other",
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
        for px in read_rgba16f(device, queue, &target) {
            assert_pixel_near(px, [0.0, 0.0, 0.0, 1.0], 0.0, "after Other");
        }

        fresh.upload(device, queue, &bright.as_source()).unwrap();
        draw_into(&mut fresh, device, queue, &target, output).unwrap();
        assert_pixel_near(
            read_rgba16f(device, queue, &target)[0],
            [1.0, 1.0, 1.0, 1.0],
            LINEAR_TOL,
            "recovered after Other",
        );

        let mut broken = bright.as_source();
        broken.planes[1].data = &[];
        assert_eq!(
            fresh.upload(device, queue, &broken),
            Err(RenderError::PlaneMismatch { plane: 1 })
        );
        draw_into(&mut fresh, device, queue, &target, output).unwrap();
        for px in read_rgba16f(device, queue, &target) {
            assert_pixel_near(px, [0.0, 0.0, 0.0, 1.0], 0.0, "after PlaneMismatch");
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
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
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
}
