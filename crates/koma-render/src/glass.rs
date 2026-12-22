//! The glass backdrop (step 5 design, section 7.6): after the scale pass, three small passes reduce the target-size
//! linear picture 4 × 4 in linear light and sRGB-encode it into a quarter-size texture, blur it horizontally into a
//! second one, and blur it vertically with the output pass's dither into the caller's `Rgba8Unorm` glass texture.

use std::num::NonZeroU64;

use crate::blur::{self, Kernel, MAX_STORED_TAPS};
use crate::frame::RenderError;
use crate::renderer::{
    Glass, fullscreen_entry_pipeline, pass_timestamps, run_fullscreen_pass, stage, texture_entry,
    uniform_buffer, uniform_entry,
};
use crate::textures::create_2d;

/// Byte size of the glass uniform buffer: the `info` vector and one `vec4<f32>` per stored tap.
pub(crate) const GLASS_SIZE: usize = 16 * (1 + MAX_STORED_TAPS);

/// The usages a glass texture needs: the last blur pass renders into it and the interface samples it.
const GLASS_USAGE: wgpu::TextureUsages =
    wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::TEXTURE_BINDING);

/// The usages of the two quarter-size intermediates: each is rendered into, then read by the next pass.
const QUARTER_USAGE: wgpu::TextureUsages =
    wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::TEXTURE_BINDING);

/// The size of the glass texture for a `target`-sized picture: a quarter of each side, rounded up, at least 1.
#[must_use]
pub fn glass_size(target: (u32, u32)) -> (u32, u32) {
    (target.0.div_ceil(4).max(1), target.1.div_ceil(4).max(1))
}

/// Whether a glass texture of `size`, `format` and `usage` suits a draw into a `target`-sized picture.
fn suits(
    size: (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
    target: (u32, u32),
) -> bool {
    size == glass_size(target)
        && format == wgpu::TextureFormat::Rgba8Unorm
        && usage.contains(GLASS_USAGE)
}

/// Refuses a draw whose glass texture does not suit its `target` (step 5 design, section 7.7); no glass suits always.
pub(crate) fn check(glass: Option<Glass<'_>>, target: &wgpu::Texture) -> Result<(), RenderError> {
    let Some(glass) = glass else {
        return Ok(());
    };
    let texture = glass.target;
    if suits(
        (texture.width(), texture.height()),
        texture.format(),
        texture.usage(),
        (target.width(), target.height()),
    ) {
        Ok(())
    } else {
        Err(RenderError::GlassTarget)
    }
}

/// Packs the glass uniforms: `[count, dither scale bits, 0, 0]`, then `(offset, weight, 0, 0)` per stored tap.
pub(crate) fn glass_uniforms(kernel: &Kernel) -> [u8; GLASS_SIZE] {
    let mut bytes = [0_u8; GLASS_SIZE];
    bytes[0..4].copy_from_slice(&kernel.count.to_le_bytes());
    bytes[4..8].copy_from_slice(&(1.0_f32 / 255.0).to_le_bytes());
    for (index, [offset, weight]) in kernel.taps.iter().enumerate() {
        let at = 16 * (index + 1);
        bytes[at..at + 4].copy_from_slice(&offset.to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&weight.to_le_bytes());
    }
    bytes
}

/// The compiled glass passes: the three pipelines, their bind group layout and sampler.
#[derive(Clone)]
pub(crate) struct GlassPipelines {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    reduce: wgpu::RenderPipeline,
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
}

/// The glass pipelines, their bind group layout, sampler and uniform buffer, made once with the renderer.
pub(crate) struct GlassPasses {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    reduce: wgpu::RenderPipeline,
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
}

/// The quarter-size intermediates of one target size and their bind groups, made with the scaled texture they read.
pub(crate) struct GlassTextures {
    reduced_view: wgpu::TextureView,
    blurred_view: wgpu::TextureView,
    reduce_group: wgpu::BindGroup,
    horizontal_group: wgpu::BindGroup,
    vertical_group: wgpu::BindGroup,
}

impl GlassPipelines {
    /// Builds the three glass pipelines from one shader module.
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koma glass layout"),
            entries: &[
                uniform_entry(0, GLASS_SIZE, fragment),
                texture_entry(
                    1,
                    wgpu::TextureSampleType::Float { filterable: true },
                    fragment,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: fragment,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("koma glass"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/glass.wgsl").into()),
        });
        let pipeline = |label, entry, format| {
            fullscreen_entry_pipeline(device, label, &layout, &module, entry, format)
        };
        let quarter = wgpu::TextureFormat::Rgba16Float;
        let reduce = pipeline("koma glass reduce", "fs_reduce", quarter);
        let horizontal = pipeline("koma glass horizontal", "fs_horizontal", quarter);
        let vertical = pipeline(
            "koma glass vertical",
            "fs_vertical",
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("koma glass bilinear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        Self {
            layout,
            sampler,
            reduce,
            horizontal,
            vertical,
        }
    }
}

impl GlassPasses {
    /// The passes of `pipelines` with a uniform buffer of their own.
    pub(crate) fn new(device: &wgpu::Device, pipelines: GlassPipelines) -> Self {
        let GlassPipelines {
            layout,
            sampler,
            reduce,
            horizontal,
            vertical,
        } = pipelines;
        Self {
            layout,
            sampler,
            uniforms: uniform_buffer(device, "koma glass uniforms", GLASS_SIZE),
            reduce,
            horizontal,
            vertical,
        }
    }

    /// Makes the quarter-size intermediates for a `target`-sized picture whose scaled texture is `scaled`.
    pub(crate) fn textures(
        &self,
        device: &wgpu::Device,
        scaled: &wgpu::TextureView,
        target: (u32, u32),
    ) -> GlassTextures {
        let (width, height) = glass_size(target);
        let quarter = |label| {
            create_2d(
                device,
                label,
                width,
                height,
                wgpu::TextureFormat::Rgba16Float,
                QUARTER_USAGE,
            )
            .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let reduced_view = quarter("koma glass reduced");
        let blurred_view = quarter("koma glass blurred");
        let group = |label, view| self.bind_group(device, label, view);
        GlassTextures {
            reduce_group: group("koma glass reduce", scaled),
            horizontal_group: group("koma glass horizontal", &reduced_view),
            vertical_group: group("koma glass vertical", &blurred_view),
            reduced_view,
            blurred_view,
        }
    }

    fn bind_group(
        &self,
        device: &wgpu::Device,
        label: &str,
        input: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.uniforms,
                        offset: 0,
                        size: NonZeroU64::new(GLASS_SIZE as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(input),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    /// Writes the kernel of `glass`'s blur and records the three passes into `glass.target`; the reduction starts
    /// the glass timestamp pair (index 8) and the vertical blur ends it (index 9).
    pub(crate) fn record(
        &self,
        belt: &mut wgpu::util::StagingBelt,
        encoder: &mut wgpu::CommandEncoder,
        textures: &GlassTextures,
        glass: Glass<'_>,
        timestamps: Option<&wgpu::QuerySet>,
    ) {
        let kernel = blur::kernel(f64::from(glass.sigma_px) / 4.0);
        stage(belt, encoder, &self.uniforms, 0, &glass_uniforms(&kernel));
        let target_view = glass
            .target
            .create_view(&wgpu::TextureViewDescriptor::default());
        run_fullscreen_pass(
            encoder,
            "koma glass reduce",
            &textures.reduced_view,
            &self.reduce,
            &textures.reduce_group,
            pass_timestamps(timestamps, Some(8), None),
        );
        run_fullscreen_pass(
            encoder,
            "koma glass horizontal",
            &textures.blurred_view,
            &self.horizontal,
            &textures.horizontal_group,
            None,
        );
        run_fullscreen_pass(
            encoder,
            "koma glass vertical",
            &target_view,
            &self.vertical,
            &textures.vertical_group,
            pass_timestamps(timestamps, None, Some(9)),
        );
    }
}

#[cfg(test)]
mod tests {
    use koma_core::{
        ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries, ColourRange,
        ColourTransfer, PixelFormat,
    };

    use super::*;
    use crate::colour::Matrix;
    use crate::renderer::{Encoding, Output, Renderer, Scaler};
    use crate::testing::{
        GlassCode, OwnedFrame, assert_glass_near, device, make_rgba8_target, read_rgba8,
        read_rgba16f, reference_glass, renderer, rgb_to_yuv_codes,
    };

    #[test]
    fn glass_size_rounds_up() {
        assert_eq!(glass_size((2561, 1601)), (641, 401));
        assert_eq!(glass_size((2560, 1600)), (640, 400));
        assert_eq!(glass_size((1, 1)), (1, 1));
        assert_eq!(glass_size((0, 0)), (1, 1));
        assert_eq!(glass_size((5, 3)), (2, 1));
    }

    #[test]
    fn glass_target_must_match_size_format_and_usage() {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let usage = GLASS_USAGE.union(wgpu::TextureUsages::COPY_SRC);
        assert!(suits((51, 30), format, usage, (203, 117)));
        assert!(suits((51, 30), format, GLASS_USAGE, (203, 117)));
        assert!(!suits((50, 30), format, usage, (203, 117)));
        assert!(!suits((51, 29), format, usage, (203, 117)));
        assert!(!suits(
            (51, 30),
            wgpu::TextureFormat::Bgra8Unorm,
            usage,
            (203, 117)
        ));
        assert!(!suits(
            (51, 30),
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
            (203, 117)
        ));
        assert!(!suits(
            (51, 30),
            format,
            wgpu::TextureUsages::TEXTURE_BINDING,
            (203, 117)
        ));
    }

    #[test]
    fn glass_uniforms_pack_count_dither_and_taps() {
        let kernel = blur::kernel(6.0);
        let bytes = glass_uniforms(&kernel);
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(word(0), kernel.count);
        assert_eq!(word(4), (1.0_f32 / 255.0).to_bits());
        assert_eq!((word(8), word(12)), (0, 0));
        for (index, tap) in kernel.taps.iter().enumerate() {
            let at = 16 * (index + 1);
            assert_eq!(word(at), tap[0].to_bits(), "tap {index}");
            assert_eq!(word(at + 4), tap[1].to_bits(), "tap {index}");
            assert_eq!((word(at + 8), word(at + 12)), (0, 0), "tap {index}");
        }
        assert_eq!(GLASS_SIZE, 608);
    }

    /// A caller's glass texture of `size`, readable by the tests.
    fn make_glass(device: &wgpu::Device, size: (u32, u32)) -> wgpu::Texture {
        create_2d(
            device,
            "test glass",
            size.0,
            size.1,
            wgpu::TextureFormat::Rgba8Unorm,
            GLASS_USAGE.union(wgpu::TextureUsages::COPY_SRC),
        )
    }

    fn with_glass<'a>(output: Output<'a>, target: &'a wgpu::Texture, sigma_px: f32) -> Output<'a> {
        Output {
            glass: Some(Glass { target, sigma_px }),
            ..output
        }
    }

    /// Draws into `target` and submits; returns the draw's result.
    fn draw(
        renderer: &mut Renderer,
        target: &wgpu::Texture,
        output: Output<'_>,
    ) -> Result<(), RenderError> {
        let (device, queue) = device();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let result = renderer.draw(device, &mut encoder, target, output);
        queue.submit([encoder.finish()]);
        result
    }

    fn zone_plate(width: u32, height: u32) -> OwnedFrame {
        let colour = ColourDescription {
            matrix: ColourMatrix::Bt709,
            range: ColourRange::Full,
            primaries: ColourPrimaries::Bt709,
            transfer: ColourTransfer::Srgb,
            chroma: ChromaLocation::Centre,
        };
        let mut frame = OwnedFrame::new(PixelFormat::Yuv444p10, width, height, colour, 0);
        let (cx, cy) = (f64::from(width) * 0.4, f64::from(height) * 0.6);
        for y in 0..height {
            for x in 0..width {
                let (dx, dy) = (f64::from(x) - cx, f64::from(y) - cy);
                let r2 = dx * dx + dy * dy;
                let rgb = [
                    0.5 + 0.45 * (0.02 * r2).cos(),
                    0.5 + 0.45 * (0.011 * r2 + 1.0).sin(),
                    0.1 + 0.8 * f64::from(x) / f64::from(width),
                ];
                let codes = rgb_to_yuv_codes(rgb, Matrix::Bt709, true, 10);
                for (plane, code) in codes.into_iter().enumerate() {
                    frame.set_sample(plane, x, y, code);
                }
            }
        }
        frame
    }

    fn flat(width: u32, height: u32, rgb: [f64; 3]) -> OwnedFrame {
        let colour = ColourDescription {
            matrix: ColourMatrix::Bt709,
            range: ColourRange::Full,
            primaries: ColourPrimaries::Bt709,
            transfer: ColourTransfer::Srgb,
            chroma: ChromaLocation::Centre,
        };
        let mut frame = OwnedFrame::new(PixelFormat::Yuv444p10, width, height, colour, 0);
        for (plane, code) in rgb_to_yuv_codes(rgb, Matrix::Bt709, true, 10)
            .into_iter()
            .enumerate()
        {
            frame.fill_plane(plane, code);
        }
        frame
    }

    /// Draws `frame` with glass into a `target_size` picture and compares the glass with the reference computed from
    /// the GPU's own scaled picture.
    fn assert_glass_matches(
        renderer: &mut Renderer,
        frame: &OwnedFrame,
        target_size: (u32, u32),
        output: Output<'_>,
        sigma_px: f32,
    ) -> Vec<GlassCode> {
        let (device, queue) = device();
        renderer.upload(device, queue, &frame.as_source()).unwrap();
        let target = make_rgba8_target(device, target_size.0, target_size.1);
        let glass = make_glass(device, glass_size(target_size));
        draw(renderer, &target, with_glass(output, &glass, sigma_px)).unwrap();
        let scaled = read_rgba16f(device, queue, renderer.scaled_texture().unwrap());
        let expected = reference_glass(&scaled, target_size, sigma_px);
        let actual = read_rgba8(device, queue, &glass);
        let label = format!("{target_size:?} {:?} sigma {sigma_px}", output.scaler);
        assert_glass_near(&actual, &expected, &label);
        expected
    }

    #[test]
    fn glass_matches_reference() {
        // One renderer for every case (each draws into a new target and glass size), as an application keeps one.
        let (device, queue) = device();
        let mut renderer = renderer();
        let plate = zone_plate(64, 48);
        let bicubic = Output::new(Scaler::Bicubic, Encoding::Srgb8);
        let bilinear = Output {
            ambient: 0.6,
            ..Output::new(Scaler::Bilinear, Encoding::Srgb8)
        };
        // Odd sizes with letterbox bars (glow on for bilinear); the scale factor 1 token, a small blur, and a sigma above the
        // clamp whose 72-texel radius is wider than the glass, so most taps read clamped edge texels.
        for (size, output, sigma) in [
            ((203, 117), bicubic, 24.0),
            ((203, 117), bilinear, 3.0),
            ((157, 201), bicubic, 200.0),
            ((641, 359), bilinear, 96.0),
            ((5, 3), bicubic, 24.0),
        ] {
            assert_glass_matches(&mut renderer, &plate, size, output, sigma);
        }
        // A flat picture with no bars, whose codes fall between two 8-bit values: the dither must spread every channel
        // over both, in proportion to where the code lies between them.
        let grey = flat(48, 36, [109.5 / 255.0, 155.5 / 255.0, 68.5 / 255.0]);
        let expected = assert_glass_matches(&mut renderer, &grey, (132, 99), bilinear, 24.0);
        renderer.upload(device, queue, &grey.as_source()).unwrap();
        let target = make_rgba8_target(device, 132, 99);
        let glass = make_glass(device, glass_size((132, 99)));
        draw(&mut renderer, &target, with_glass(bilinear, &glass, 24.0)).unwrap();
        assert_dithered(&read_rgba8(device, queue, &glass), &expected);
    }

    /// Every channel of a flat glass takes the two codes around its reference code, the upper one about as often as
    /// the code's fraction says (the dither's average), not a single rounded code.
    #[allow(clippy::cast_precision_loss)] // pixel counts are small
    fn assert_dithered(actual: &[[u8; 4]], expected: &[GlassCode]) {
        let count = expected.len() as f64;
        for c in 0..3 {
            let code = expected.iter().map(|e| e.codes[c]).sum::<f64>() / count;
            let (low, fraction) = (code.floor(), code - code.floor());
            assert!((0.3..=0.7).contains(&fraction), "ch {c}: code {code}");
            assert!(
                actual
                    .iter()
                    .all(|p| [low, low + 1.0].contains(&f64::from(p[c])))
            );
            let upper = actual.iter().filter(|p| f64::from(p[c]) > low).count() as f64 / count;
            assert!(
                (upper - fraction).abs() <= 0.25,
                "ch {c}: {upper} vs {fraction}"
            );
        }
    }

    #[test]
    fn glass_without_frame_is_opaque_black() {
        let (device, queue) = device();
        let mut renderer = renderer();
        let target = make_rgba8_target(device, 21, 13);
        let glass = make_glass(device, (6, 4));
        let output = with_glass(Output::new(Scaler::Bilinear, Encoding::Srgb8), &glass, 24.0);
        draw(&mut renderer, &target, output).unwrap();
        assert!(
            read_rgba8(device, queue, &target)
                .iter()
                .all(|&p| p == [0, 0, 0, 255])
        );
        assert!(
            read_rgba8(device, queue, &glass)
                .iter()
                .all(|&p| p == [0, 0, 0, 255])
        );
    }

    /// A draw with `bad` as its glass texture is refused before anything is recorded: neither the picture nor
    /// `bad` changes, no histogram is counted, and with no frame the picture is not even cleared.
    fn assert_refused(bad: &wgpu::Texture, read: impl Fn(&wgpu::Texture) -> Vec<u8>) {
        let (device, queue) = device();
        let mut renderer = renderer();
        let target = make_rgba8_target(device, 40, 24);
        let output = with_glass(Output::new(Scaler::Bilinear, Encoding::Srgb8), bad, 24.0);
        let untouched = read(bad);
        assert_eq!(
            draw(&mut renderer, &target, output),
            Err(RenderError::GlassTarget)
        );
        assert!(
            read_rgba8(device, queue, &target)
                .iter()
                .all(|&p| p == [0; 4])
        );

        let mut pq = flat(16, 8, [0.5, 0.5, 0.5]);
        pq.colour.transfer = ColourTransfer::Pq;
        renderer.upload(device, queue, &pq.as_source()).unwrap();
        let plain = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        draw(&mut renderer, &target, plain).unwrap();
        let picture = read_rgba8(device, queue, &target);
        let new_frame = Output {
            frame: crate::renderer::FrameTiming {
                new: true,
                ..plain.frame
            },
            ..output
        };
        let awaited = renderer.awaited_for_test();
        assert_eq!(
            draw(&mut renderer, &target, new_frame),
            Err(RenderError::GlassTarget)
        );
        assert_eq!(renderer.awaited_for_test(), awaited);
        assert_eq!(read_rgba8(device, queue, &target), picture);
        assert_eq!(read(bad), untouched);
    }

    fn texture(
        size: (u32, u32),
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        create_2d(&device().0, "test bad glass", size.0, size.1, format, usage)
    }

    fn bytes8(texture: &wgpu::Texture) -> Vec<u8> {
        let (device, queue) = device();
        read_rgba8(device, queue, texture)
            .into_iter()
            .flatten()
            .collect()
    }

    #[test]
    fn glass_target_wrong_size_submits_nothing() {
        let usage = GLASS_USAGE.union(wgpu::TextureUsages::COPY_SRC);
        for size in [(9, 6), (10, 5), (11, 6)] {
            assert_refused(
                &texture(size, wgpu::TextureFormat::Rgba8Unorm, usage),
                bytes8,
            );
        }
    }

    #[test]
    fn glass_target_wrong_format_submits_nothing() {
        let usage = GLASS_USAGE.union(wgpu::TextureUsages::COPY_SRC);
        assert_refused(
            &texture((10, 6), wgpu::TextureFormat::Rgba16Float, usage),
            |t| {
                let (device, queue) = device();
                read_rgba16f(device, queue, t)
                    .into_iter()
                    .flatten()
                    .flat_map(f32::to_le_bytes)
                    .collect()
            },
        );
    }

    #[test]
    fn glass_target_without_render_or_binding_usage_submits_nothing() {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let copy = wgpu::TextureUsages::COPY_SRC;
        for usage in [
            wgpu::TextureUsages::RENDER_ATTACHMENT,
            wgpu::TextureUsages::TEXTURE_BINDING,
        ] {
            assert_refused(&texture((10, 6), format, usage.union(copy)), bytes8);
        }
    }

    #[test]
    fn no_glass_output_unchanged() {
        let (device, queue) = device();
        let plate = zone_plate(64, 48);
        for scaler in [Scaler::Bilinear, Scaler::Bicubic] {
            let plain = Output {
                ambient: 0.5,
                ..Output::new(scaler, Encoding::Srgb8)
            };
            let mut renderer = renderer();
            renderer.upload(device, queue, &plate.as_source()).unwrap();
            let target = make_rgba8_target(device, 203, 117);
            draw(&mut renderer, &target, plain).unwrap();
            let without = read_rgba8(device, queue, &target);
            let glass = make_glass(device, glass_size((203, 117)));
            draw(&mut renderer, &target, with_glass(plain, &glass, 24.0)).unwrap();
            assert_eq!(
                read_rgba8(device, queue, &target),
                without,
                "{scaler:?} with glass"
            );
            draw(&mut renderer, &target, plain).unwrap();
            assert_eq!(
                read_rgba8(device, queue, &target),
                without,
                "{scaler:?} after glass"
            );
        }
    }
}
