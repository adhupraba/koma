//! The subtitle canvas the player hands over, and the texture the renderer keeps it in (step 6 design, section 6.6).

use std::num::NonZeroU64;

use crate::frame::RenderError;
use crate::layout::Rect;
use crate::renderer::{pass_timestamps, stage, texture_entry, uniform_buffer, uniform_entry};
use crate::subtitle_staging::SubtitleSlot;
use crate::textures::create_2d;

/// Byte size of the subtitle uniform block: the canvas-to-target ratio per axis and padding.
const SUBTITLE_SIZE: usize = 16;

/// The subtitles over the whole picture, lent for one [`crate::Renderer::set_subtitles`] call.
#[derive(Clone, Copy, Debug)]
pub struct SubtitleImage<'a> {
    /// Row-major premultiplied, sRGB-encoded RGBA8, exactly width * height * 4 bytes.
    pub pixels: &'a [u8],
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The box holding every non-zero pixel; `None` when there is none.
    pub content: Option<Rect>,
}

impl SubtitleImage<'_> {
    /// Refuses a zero side or one above `max_side`, a byte length other than the size needs, and a content box that
    /// is empty or leaves the image.
    pub(crate) fn check(&self, max_side: u32) -> Result<(), RenderError> {
        let bytes = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|pixels| pixels.checked_mul(4));
        let inside = |start: u32, length: u32, side: u32| {
            length > 0 && u64::from(start) + u64::from(length) <= u64::from(side)
        };
        let fits = self.width > 0
            && self.height > 0
            && self.width <= max_side
            && self.height <= max_side
            && bytes == Some(self.pixels.len())
            && self.content.is_none_or(|area| {
                inside(area.x, area.width, self.width) && inside(area.y, area.height, self.height)
            });
        fits.then_some(()).ok_or(RenderError::SubtitleImage)
    }
}

/// The pixels written around the content. The pass reads at most one pixel beyond it ([`touched`]); the second covers the
/// rounding of the shader's `f32` arithmetic. Both are zero in the image, so they also erase what the texture held there.
const BORDER: u32 = 2;

/// `content` with [`BORDER`] pixels on every side, as far as a `canvas` of that size has them.
pub(crate) fn with_border(content: Rect, canvas: (u32, u32)) -> Rect {
    let axis = |start: u32, length: u32, side: u32| {
        let first = start.saturating_sub(BORDER);
        (first, (start + length + BORDER).min(side) - first)
    };
    let (x, width) = axis(content.x, content.width, canvas.0);
    let (y, height) = axis(content.y, content.height, canvas.1);
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// The target pixels of which one of the four taps can fall on `content`, when a `canvas` is stretched over the whole
/// `target`; `None` when no pixel does.
fn touched(content: Rect, canvas: (u32, u32), target: (u32, u32)) -> Option<Rect> {
    // Target pixel t reads at u = (t + 0.5) * canvas / target - 0.5, and reads content when x - 1 < u < x + width.
    let axis = |x: u32, width: u32, canvas: u32, target: u32| {
        let (side, pixels) = (i64::from(canvas), i64::from(target));
        let first_at = |edge: i64| {
            let numerator = edge * pixels - side;
            // The smallest t not below numerator / 2 side.
            (numerator + 2 * side - 1)
                .div_euclid(2 * side)
                .clamp(0, pixels)
        };
        let start = first_at(2 * i64::from(x) - 1);
        let end = first_at(2 * (i64::from(x) + i64::from(width)) + 1);
        let length = u32::try_from(end - start).ok().filter(|&n| n > 0);
        u32::try_from(start).ok().zip(length)
    };
    let (x, width) = axis(content.x, content.width, canvas.0, target.0)?;
    let (y, height) = axis(content.y, content.height, canvas.1, target.1)?;
    Some(Rect {
        x,
        y,
        width,
        height,
    })
}

/// The canvas texture and the bind group that reads it, made and replaced together.
pub(crate) struct Canvas {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

/// The subtitle pass, the canvas texture and what of it is shown.
pub(crate) struct SubtitleLayer {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    canvas: Option<Canvas>,
    /// A staged image of the canvas's size that the next draw copies into the texture.
    pending: Option<SubtitleSlot>,
    /// The content box of the image that is set. The texture is right inside it and its border; elsewhere it may hold
    /// what an earlier image left, which the pass does not read.
    shown: Option<Rect>,
}

/// The compiled subtitle pass: its pipeline and bind group layout.
#[derive(Clone)]
pub(crate) struct SubtitlePipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl SubtitlePipeline {
    /// Builds the pipeline with the renderer rather than at the first subtitle, which would stall the UI thread.
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koma subtitles layout"),
            entries: &[
                uniform_entry(0, SUBTITLE_SIZE, fragment),
                texture_entry(
                    1,
                    wgpu::TextureSampleType::Float { filterable: false },
                    fragment,
                ),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("koma subtitles"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/subtitles.wgsl").into()),
        });
        Self {
            pipeline: blend_pipeline(device, &layout, &module),
            layout,
        }
    }
}

impl SubtitleLayer {
    /// The pass of `pipeline` with a uniform buffer of its own and nothing to show.
    pub(crate) fn new(device: &wgpu::Device, pipeline: SubtitlePipeline) -> Self {
        let SubtitlePipeline { pipeline, layout } = pipeline;
        Self {
            pipeline,
            layout,
            uniforms: uniform_buffer(device, "koma subtitles uniforms", SUBTITLE_SIZE),
            canvas: None,
            pending: None,
            shown: None,
        }
    }

    /// Uploads the content box of `image` and its border; see [`crate::Renderer::set_subtitles`].
    pub(crate) fn set(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: Option<&SubtitleImage<'_>>,
    ) -> Result<(), RenderError> {
        if let Some(image) = image {
            image.check(device.limits().max_texture_dimension_2d)?;
        }
        let Some((image, content)) = image.and_then(|image| Some((image, image.content?))) else {
            self.pending = None;
            self.shown = None;
            return Ok(());
        };
        let size = (image.width, image.height);
        let upload = with_border(content, size);
        let first = u64::from(upload.y) * u64::from(image.width) + u64::from(upload.x);
        queue.write_texture(
            self.canvas_of(device, size).part(upload),
            image.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: first * 4,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: None,
            },
            extent(upload),
        );
        self.pending = None;
        self.shown = Some(content);
        Ok(())
    }

    /// Shows none, and drops a staged image that waits.
    pub(crate) fn forget(&mut self) {
        self.pending = None;
        self.shown = None;
    }

    /// Takes a staged image for the next draw to copy; see [`crate::Renderer::set_subtitles_staged`].
    pub(crate) fn set_staged(&mut self, device: &wgpu::Device, slot: SubtitleSlot) {
        self.canvas_of(device, slot.canvas);
        self.shown = Some(slot.content);
        self.pending = Some(slot);
    }

    /// The canvas, made anew when it is not of `size`.
    fn canvas_of(&mut self, device: &wgpu::Device, size: (u32, u32)) -> &Canvas {
        self.canvas.take_if(|canvas| canvas.size() != size);
        self.canvas
            .get_or_insert_with(|| Canvas::new(device, &self.layout, &self.uniforms, size))
    }

    /// Whether a staged image waits for a draw.
    pub(crate) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Records the copy of the staged image into the texture, if one waits.
    pub(crate) fn copy_pending(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let Some((canvas, slot)) = self.canvas.as_ref().zip(self.pending.take()) else {
            return;
        };
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: slot.buffer.buffer(),
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(slot.stride),
                    rows_per_image: None,
                },
            },
            canvas.part(slot.upload),
            extent(slot.upload),
        );
        slot.buffer.return_on_submit(encoder);
    }

    /// Hides the subtitles when a failed draw took the staged image that `had_pending` says was waiting before it: the
    /// commands never ran, so the texture does not hold that image.
    pub(crate) fn draw_failed(&mut self, had_pending: bool) {
        if had_pending && !self.has_pending() {
            self.shown = None;
        }
    }

    /// The canvas and the pixels of `target` its shown content can change; `None` when the pass has nothing to draw.
    pub(crate) fn drawable(&self, target: (u32, u32)) -> Option<(&Canvas, Rect)> {
        self.canvas
            .as_ref()
            .zip(self.shown())
            .and_then(|(canvas, content)| {
                let area = touched(content, canvas.size(), target);
                area.map(|area| (canvas, area))
            })
    }

    /// Records the pass that blends what [`SubtitleLayer::drawable`] gave for `target` into `target_view`, with
    /// timestamp pair 10 and 11.
    pub(crate) fn record(
        &self,
        (canvas, area): (&Canvas, Rect),
        belt: &mut wgpu::util::StagingBelt,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        target: (u32, u32),
        timestamps: Option<&wgpu::QuerySet>,
    ) {
        stage(
            belt,
            encoder,
            &self.uniforms,
            0,
            &subtitle_uniforms(canvas.size(), target),
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("koma subtitles"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: pass_timestamps(timestamps, Some(10), Some(11)),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_scissor_rect(area.x, area.y, area.width, area.height);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &canvas.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The box of the shown content in canvas pixels; `None` when there is nothing to draw.
    pub(crate) fn shown(&self) -> Option<Rect> {
        self.shown
    }

    #[cfg(test)]
    pub(crate) fn texture(&self) -> Option<&wgpu::Texture> {
        self.canvas.as_ref().map(|canvas| &canvas.texture)
    }
}

/// The size of `area` for a texture copy.
fn extent(area: Rect) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: area.width,
        height: area.height,
        depth_or_array_layers: 1,
    }
}

impl Canvas {
    fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }

    /// The texture from the corner of `area` on, as the target of a copy.
    fn part(&self, area: Rect) -> wgpu::TexelCopyTextureInfo<'_> {
        wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d {
                x: area.x,
                y: area.y,
                z: 0,
            },
            ..self.texture.as_image_copy()
        }
    }

    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        size: (u32, u32),
    ) -> Self {
        let texture = canvas_texture(device, size);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("koma subtitles"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: uniforms,
                        offset: 0,
                        size: NonZeroU64::new(SUBTITLE_SIZE as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Self {
            texture,
            bind_group,
        }
    }
}

/// A full-target triangle that blends its premultiplied colour over what the scaled texture holds.
fn blend_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("koma subtitles"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("koma subtitles"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Packs the subtitle uniforms: `[canvas / target across, down, 0, 0]` as `f32`; exactly 1 at equal sizes.
fn subtitle_uniforms(canvas: (u32, u32), target: (u32, u32)) -> [u8; SUBTITLE_SIZE] {
    // Texture sides are far below 2^24, so both conversions are exact.
    #[allow(clippy::cast_precision_loss)]
    let ratio = [
        canvas.0 as f32 / target.0 as f32,
        canvas.1 as f32 / target.1 as f32,
    ];
    let mut bytes = [0_u8; SUBTITLE_SIZE];
    bytes[0..4].copy_from_slice(&ratio[0].to_le_bytes());
    bytes[4..8].copy_from_slice(&ratio[1].to_le_bytes());
    bytes
}

/// A canvas texture of `size`; wgpu clears what a first partial write leaves out.
fn canvas_texture(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::Texture {
    let usage = wgpu::TextureUsages::TEXTURE_BINDING.union(wgpu::TextureUsages::COPY_DST);
    #[cfg(test)]
    let usage = usage.union(wgpu::TextureUsages::COPY_SRC);
    create_2d(
        device,
        "koma subtitles",
        width,
        height,
        wgpu::TextureFormat::Rgba8Unorm,
        usage,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    use koma_core::PixelFormat;

    use crate::colour::Matrix;
    use crate::glass::glass_size;
    use crate::renderer::{Encoding, Glass, Output, Renderer, Scaler};
    use crate::subtitle_staging::SubtitleStaging;
    use crate::testing::{
        OwnedFrame, assert_glass_near, assert_image_near, device, linear_bt709_colour,
        make_rgba8_target, read_rgba8, read_rgba16f, reference_glass, reference_with_subtitles,
        render_on, renderer,
    };

    const SRGB: Output<'static> = Output::new(Scaler::Bilinear, Encoding::Srgb8);

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn the_border_stops_at_the_canvas() {
        let canvas = (20, 10);
        assert_eq!(
            with_border(rect(5, 4, 6, 3), canvas),
            rect(3, 2, 10, 7),
            "two pixels on every side"
        );
        assert_eq!(with_border(rect(1, 0, 2, 1), canvas), rect(0, 0, 5, 3));
        assert_eq!(with_border(rect(17, 7, 2, 3), canvas), rect(15, 5, 5, 5));
        assert_eq!(with_border(rect(0, 0, 20, 10), canvas), rect(0, 0, 20, 10));
    }

    /// The span of `touched` along one axis, with the other axis whole and at its own size.
    fn spans(x: u32, w: u32, canvas: u32, target: u32) -> [Option<(u32, u32)>; 2] {
        let across = touched(rect(x, 0, w, 1), (canvas, 1), (target, 1));
        let down = touched(rect(0, x, 1, w), (1, canvas), (1, target));
        [
            across.map(|area| {
                assert_eq!((area.y, area.height), (0, 1));
                (area.x, area.x + area.width)
            }),
            down.map(|area| {
                assert_eq!((area.x, area.width), (0, 1));
                (area.y, area.y + area.height)
            }),
        ]
    }

    #[test]
    fn touched_is_exact() {
        for (x, w, canvas, target, expected) in [
            (4, 2, 16, 16, Some((3, 6))),
            (2, 2, 8, 16, Some((3, 9))),
            (15, 1, 16, 8, Some((7, 8))),
            (0, 16, 16, 16, Some((0, 16))),
            (0, 1, 16, 4, None),
        ] {
            assert_eq!(
                spans(x, w, canvas, target),
                [expected; 2],
                "x={x} w={w} canvas={canvas} target={target}"
            );
        }
    }

    #[test]
    fn touched_holds_every_pixel_that_reads_content() {
        for (canvas, target) in (1..=9).flat_map(|c| (1..=9).map(move |t| (c, t))) {
            for (x, w) in (0..canvas).flat_map(|x| (1..=canvas - x).map(move |w| (x, w))) {
                let found = spans(x, w, canvas, target);
                for t in 0..target {
                    let u = (f64::from(t) + 0.5) * f64::from(canvas) / f64::from(target) - 0.5;
                    let last = f64::from(canvas - 1);
                    let meets = |tap: f64| {
                        let tap = tap.clamp(0.0, last);
                        tap >= f64::from(x) && tap < f64::from(x + w)
                    };
                    let second = u > u.floor() && meets(u.floor() + 1.0);
                    if meets(u.floor()) || second {
                        for span in found {
                            assert!(
                                span.is_some_and(|(start, end)| (start..end).contains(&t)),
                                "x={x} w={w} canvas={canvas} target={target} t={t}: {span:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Repeats the shader's `f32` arithmetic, with and without a fused multiply-add, for every pixel the pass draws.
    fn assert_taps_in_the_border((x, w): (u32, u32), canvas: u32, target: u32) {
        // Every side and every whole number here is far below 2^24.
        #[allow(clippy::cast_precision_loss)]
        let float = |n: u32| n as f32;
        let held = with_border(rect(x, 0, w, 1), (canvas, 1));
        let ratio = float(canvas) / float(target);
        let [Some((start, end)), _] = spans(x, w, canvas, target) else {
            return;
        };
        for t in start..end {
            let centre = float(t) + 0.5;
            for p in [centre * ratio - 0.5, centre.mul_add(ratio, -0.5)] {
                for tap in [p.floor(), p.floor() + 1.0] {
                    let tap = tap.clamp(0.0, float(canvas - 1));
                    assert!(
                        tap >= float(held.x) && tap < float(held.x + held.width),
                        "x={x} w={w} canvas={canvas} target={target} t={t}: {tap} outside {held:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_pass_reads_only_the_content_and_its_border() {
        for (canvas, target) in (1..=9).flat_map(|c| (1..=9).map(move |t| (c, t))) {
            for (x, w) in (0..canvas).flat_map(|x| (1..=canvas - x).map(move |w| (x, w))) {
                assert_taps_in_the_border((x, w), canvas, target);
            }
        }
        for (canvas, target) in [
            (3072, 3840),
            (3840, 2160),
            (2560, 2559),
            (16_383, 16_384),
            (16_384, 16_383),
            (16_384, 5),
            (5, 16_384),
        ] {
            for x in [0, 1, canvas / 3, canvas / 2, canvas - 2, canvas - 1] {
                assert_taps_in_the_border((x, 1), canvas, target);
                assert_taps_in_the_border((x, canvas - x), canvas, target);
            }
        }
    }

    #[test]
    fn check_refuses_images_that_do_not_fit() {
        let bytes = [0_u8; 33];
        let image = SubtitleImage {
            pixels: &bytes[..32],
            width: 4,
            height: 2,
            content: Some(rect(0, 0, 4, 2)),
        };
        assert_eq!(image.check(4), Ok(()));
        // The larger side may equal the limit but not pass it, whichever side it is.
        let tall = SubtitleImage {
            width: 2,
            height: 4,
            content: None,
            ..image
        };
        assert_eq!(tall.check(4), Ok(()));
        for refused in [image, tall] {
            assert_eq!(refused.check(3), Err(RenderError::SubtitleImage));
        }

        let empty = |width, height| SubtitleImage {
            pixels: &[],
            width,
            height,
            content: None,
        };
        let with_content = |content| SubtitleImage {
            content: Some(content),
            ..image
        };
        for (case, refused) in [
            SubtitleImage {
                pixels: &bytes[..31],
                ..image
            },
            SubtitleImage {
                pixels: &bytes[..33],
                ..image
            },
            empty(0, 2),
            empty(4, 0),
            with_content(rect(1, 0, 4, 2)),
            with_content(rect(0, 1, 4, 2)),
            with_content(rect(0, 0, 0, 2)),
            with_content(rect(0, 0, 4, 0)),
            with_content(rect(u32::MAX, 0, 1, 1)),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                refused.check(8),
                Err(RenderError::SubtitleImage),
                "case {case}"
            );
        }
    }

    /// An image whose bytes are all `value` inside `content` and zero outside it.
    struct Picture {
        bytes: Vec<u8>,
        width: u32,
        height: u32,
        content: Option<Rect>,
    }

    impl Picture {
        fn new(width: u32, height: u32, content: Rect, value: u8) -> Self {
            let mut picture = Self {
                bytes: vec![0; (width * height * 4) as usize],
                width,
                height,
                content: Some(content),
            };
            for y in content.y..content.y + content.height {
                for x in content.x..content.x + content.width {
                    picture.put(x, y, value);
                }
            }
            picture
        }

        fn put(&mut self, x: u32, y: u32, value: u8) {
            let start = ((y * self.width + x) * 4) as usize;
            self.bytes[start..start + 4].fill(value);
        }

        fn image(&self) -> SubtitleImage<'_> {
            SubtitleImage {
                pixels: &self.bytes,
                width: self.width,
                height: self.height,
                content: self.content,
            }
        }
    }

    fn set(renderer: &mut Renderer, picture: Option<&Picture>) -> Result<(), RenderError> {
        let (device, queue) = device();
        let image = picture.map(Picture::image);
        renderer.set_subtitles(device, queue, image.as_ref())
    }

    /// Gives `picture` to `renderer` through `staging`, as the player does.
    fn stage_picture(renderer: &mut Renderer, staging: &mut SubtitleStaging, picture: &Picture) {
        let (device, _) = device();
        let slot = staging.write(&picture.image()).expect("a staged image");
        renderer.set_subtitles_staged(device, slot);
    }

    fn held(renderer: &Renderer) -> (wgpu::Texture, Vec<u8>) {
        let (device, queue) = device();
        let texture = renderer.subtitles.texture().expect("a subtitle texture");
        let pixels = read_rgba8(device, queue, texture);
        (texture.clone(), pixels.into_flattened())
    }

    /// Submits the copy of a staged image alone, without the passes of a draw.
    fn copy_staged(renderer: &mut Renderer) {
        let (device, queue) = device();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.subtitles.copy_pending(&mut encoder);
        queue.submit([encoder.finish()]);
    }

    #[test]
    fn an_upload_writes_the_content_and_its_border() {
        let (device, _) = device();
        let mut staging = SubtitleStaging::new(device.clone());
        for staged in [false, true] {
            let mut renderer = renderer();
            let mut give = |renderer: &mut Renderer, picture: &Picture| {
                if staged {
                    stage_picture(renderer, &mut staging, picture);
                    copy_staged(renderer);
                } else {
                    set(renderer, Some(picture)).unwrap();
                }
                assert_eq!(renderer.subtitles.shown(), picture.content);
            };
            let full = Picture::new(9, 8, rect(0, 0, 9, 8), 10);
            give(&mut renderer, &full);
            let (texture, pixels) = held(&renderer);
            assert_eq!(pixels, full.bytes, "staged={staged}");

            // Zeros reach two pixels past the content; what lies beyond stays as it was.
            let mut small = Picture::new(9, 8, rect(3, 4, 2, 1), 20);
            small.put(8, 0, 99);
            give(&mut renderer, &small);
            let mut expected = full;
            for (y, x) in (2..7).flat_map(|y| (1..7).map(move |x| (y, x))) {
                expected.put(x, y, 0);
            }
            expected.put(3, 4, 20);
            expected.put(4, 4, 20);
            let (reused, pixels) = held(&renderer);
            assert_eq!(pixels, expected.bytes, "staged={staged}");
            assert_eq!(reused, texture, "the same size keeps its texture");

            // Another size gets a new texture, clear outside what is written.
            let other = Picture::new(12, 5, rect(9, 1, 3, 2), 40);
            give(&mut renderer, &other);
            let (texture, pixels) = held(&renderer);
            assert_eq!((texture.width(), texture.height()), (12, 5));
            assert_eq!(pixels, other.bytes, "staged={staged}");
        }
    }

    #[test]
    fn nothing_to_show_or_a_refused_image_uploads_nothing() {
        let (device, _) = device();
        let mut renderer = renderer();
        let first = Picture::new(8, 8, rect(1, 1, 2, 2), 10);
        set(&mut renderer, Some(&first)).unwrap();
        let (texture, _) = held(&renderer);

        let mut nothing = Picture::new(8, 8, rect(0, 0, 8, 8), 50);
        nothing.content = None;
        for hidden in [None, Some(&nothing)] {
            set(&mut renderer, Some(&first)).unwrap();
            set(&mut renderer, hidden).unwrap();
            assert_eq!(renderer.subtitles.shown(), None);
            assert_eq!(held(&renderer).1, first.bytes);
        }

        set(&mut renderer, Some(&first)).unwrap();
        let mut broken = Picture::new(8, 8, rect(0, 0, 8, 8), 60);
        broken.bytes.pop();
        // A side beyond the device's limit is refused: creating that texture would be fatal.
        let side = device.limits().max_texture_dimension_2d + 1;
        let wide = Picture::new(side, 1, rect(0, 0, 1, 1), 70);
        let tall = Picture::new(1, side, rect(0, 0, 1, 1), 70);
        for refused in [&broken, &wide, &tall] {
            assert_eq!(
                set(&mut renderer, Some(refused)),
                Err(RenderError::SubtitleImage)
            );
        }
        assert_eq!(renderer.subtitles.shown(), first.content);
        assert_eq!(held(&renderer), (texture, first.bytes));
    }

    /// Opaque white, yellow (#FFE27A) at alpha 128, black at alpha 217, a pixel of alpha 1, a clear pixel, and a
    /// colour brighter than its alpha, which the shader clamps; all premultiplied.
    const PALETTE: [[u8; 4]; 6] = [
        [255, 255, 255, 255],
        [128, 114, 61, 128],
        [0, 0, 0, 217],
        [1, 1, 1, 1],
        [0, 0, 0, 0],
        [200, 0, 0, 100],
    ];

    /// A canvas of `size` that cycles through [`PALETTE`] inside `content` and is clear outside it.
    fn canvas((width, height): (u32, u32), content: Rect) -> Picture {
        let mut picture = Picture::new(width, height, content, 0);
        for y in content.y..content.y + content.height {
            for x in content.x..content.x + content.width {
                let start = ((y * width + x) * 4) as usize;
                picture.bytes[start..start + 4]
                    .copy_from_slice(&PALETTE[(x + 2 * y) as usize % PALETTE.len()]);
            }
        }
        picture
    }

    /// A 16 × 12 SDR frame whose colour changes across and down.
    fn ramp() -> OwnedFrame {
        let colour = linear_bt709_colour(Matrix::Bt709, true);
        let mut frame = OwnedFrame::new(PixelFormat::Yuv444p, 16, 12, colour, 0);
        for y in 0..12_u16 {
            for x in 0..16_u16 {
                frame.set_sample(0, x.into(), y.into(), 30 + 10 * x + 5 * y);
                frame.set_sample(1, x.into(), y.into(), 90 + 5 * x);
                frame.set_sample(2, x.into(), y.into(), 100 + 5 * y);
            }
        }
        frame
    }

    /// Draws `frame` with the subtitles `renderer` has and compares it with the reference under `shown`.
    fn assert_shows(renderer: &mut Renderer, frame: &OwnedFrame, shown: &Picture, case: &str) {
        let target = (24, 18);
        let actual = render_on(renderer, &frame.as_source(), target, SRGB);
        let expected = reference_with_subtitles(&frame.as_source(), target, SRGB, &shown.image());
        assert_image_near(&actual, &expected, case);
    }

    #[test]
    fn subtitles_match_the_reference() {
        // One renderer for every case, as an application keeps one, so each image must also cover the one before.
        let (device, _) = device();
        let mut renderer = renderer();
        let mut staging = SubtitleStaging::new(device.clone());
        let frame = ramp();
        let target = (24, 18);
        let plain = render_on(&mut renderer, &frame.as_source(), target, SRGB);

        for (case, size, content) in [
            ("same size", (24, 18), rect(0, 0, 24, 18)),
            ("small box", (24, 18), rect(5, 4, 6, 3)),
            ("stretched", (16, 12), rect(0, 0, 16, 12)),
            ("small box stretched", (16, 12), rect(3, 2, 5, 4)),
            ("top left corner stretched", (16, 12), rect(0, 0, 2, 3)),
            ("shrunk", (31, 21), rect(0, 0, 31, 21)),
            ("small box shrunk", (31, 21), rect(8, 9, 7, 2)),
            ("bottom right corner shrunk", (31, 21), rect(28, 20, 3, 1)),
        ] {
            let picture = canvas(size, content);
            set(&mut renderer, Some(&picture)).unwrap();
            assert_shows(&mut renderer, &frame, &picture, case);
        }
        for (case, size, content) in [
            ("staged, same size", (24, 18), rect(0, 0, 24, 18)),
            ("staged, small box", (24, 18), rect(5, 4, 6, 3)),
            ("staged, bottom right", (24, 18), rect(20, 17, 4, 1)),
            ("staged, stretched", (16, 12), rect(0, 0, 16, 12)),
            ("staged, small box stretched", (16, 12), rect(3, 2, 5, 4)),
            ("staged, top left stretched", (16, 12), rect(0, 0, 2, 3)),
            ("staged, shrunk", (31, 21), rect(0, 0, 31, 21)),
            ("staged, small box shrunk", (31, 21), rect(8, 9, 7, 2)),
        ] {
            let picture = canvas(size, content);
            stage_picture(&mut renderer, &mut staging, &picture);
            assert_shows(&mut renderer, &frame, &picture, case);
        }

        set(&mut renderer, None).unwrap();
        let cleared = render_on(&mut renderer, &frame.as_source(), target, SRGB);
        assert_eq!(cleared, plain, "cleared");

        assert_glass_shows_subtitles(&mut renderer, &frame, target, SRGB);
    }

    #[test]
    fn the_last_subtitles_given_are_the_ones_drawn() {
        let (device, queue) = device();
        let mut renderer = renderer();
        let mut staging = SubtitleStaging::new(device.clone());
        let frame = ramp();
        let old = canvas((24, 18), rect(2, 2, 20, 14));
        let new = canvas((24, 18), rect(5, 4, 6, 3));

        // Without a frame the draw only clears, and the image waits for the first one that shows a picture.
        stage_picture(&mut renderer, &mut staging, &old);
        let target = make_rgba8_target(device, 24, 18);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.draw(device, &mut encoder, &target, SRGB).unwrap();
        queue.submit([encoder.finish()]);
        assert!(renderer.subtitles.has_pending());
        assert_shows(&mut renderer, &frame, &old, "staged before the first frame");
        assert!(!renderer.subtitles.has_pending());
        assert_shows(&mut renderer, &frame, &old, "drawn again");

        stage_picture(&mut renderer, &mut staging, &old);
        stage_picture(&mut renderer, &mut staging, &new);
        assert_shows(&mut renderer, &frame, &new, "staged twice");

        stage_picture(&mut renderer, &mut staging, &old);
        set(&mut renderer, Some(&new)).unwrap();
        assert!(!renderer.subtitles.has_pending());
        assert_shows(&mut renderer, &frame, &new, "staged, then direct");

        set(&mut renderer, Some(&old)).unwrap();
        stage_picture(&mut renderer, &mut staging, &new);
        assert_shows(&mut renderer, &frame, &new, "direct, then staged");

        stage_picture(&mut renderer, &mut staging, &old);
        set(&mut renderer, None).unwrap();
        assert!(!renderer.subtitles.has_pending());
        assert_eq!(renderer.subtitles.shown(), None);

        // A refused image changes nothing, so the staged one still waits.
        stage_picture(&mut renderer, &mut staging, &old);
        let mut broken = canvas((24, 18), rect(0, 0, 24, 18));
        broken.bytes.pop();
        assert!(set(&mut renderer, Some(&broken)).is_err());
        assert_shows(&mut renderer, &frame, &old, "staged, then refused");
    }

    #[test]
    fn a_copy_that_never_ran_hides_the_subtitles() {
        let (device, _) = device();
        let mut renderer = renderer();
        let mut staging = SubtitleStaging::new(device.clone());
        let picture = Picture::new(8, 8, rect(1, 1, 2, 2), 10);

        // Nothing was waiting before the failed draw, so the texture holds what is shown.
        set(&mut renderer, Some(&picture)).unwrap();
        renderer.subtitles.draw_failed(false);
        assert_eq!(renderer.subtitles.shown(), picture.content);

        // The draw failed before it recorded the copy: the image still waits.
        stage_picture(&mut renderer, &mut staging, &picture);
        renderer.subtitles.draw_failed(true);
        assert!(renderer.subtitles.has_pending());
        assert_eq!(renderer.subtitles.shown(), picture.content);
        assert!(renderer.has_subtitles());

        // It failed afterwards: the encoder is dropped and the copy with it.
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.subtitles.copy_pending(&mut encoder);
        drop(encoder);
        renderer.subtitles.draw_failed(true);
        assert_eq!(renderer.subtitles.shown(), None);
        assert!(!renderer.has_subtitles());
    }

    #[test]
    fn a_hardware_draw_that_fails_after_the_copy_hides_the_subtitles() {
        let (device, _) = device();
        let mut renderer = renderer();
        let mut staging = SubtitleStaging::new(device.clone());
        let picture = Picture::new(8, 8, rect(1, 1, 2, 2), 10);
        stage_picture(&mut renderer, &mut staging, &picture);
        let failed = renderer.submit_gpu_draw(|renderer| {
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            renderer.subtitles.copy_pending(&mut encoder);
            Err(RenderError::HardwareImport)
        });
        assert_eq!(failed.err(), Some(RenderError::HardwareImport));
        assert_eq!(renderer.subtitles.shown(), None);
    }

    /// The glass is made from the picture with its subtitles.
    fn assert_glass_shows_subtitles(
        renderer: &mut Renderer,
        frame: &OwnedFrame,
        target: (u32, u32),
        output: Output<'_>,
    ) {
        let (device, queue) = device();
        let (width, height) = glass_size(target);
        let glass = create_2d(
            device,
            "test subtitle glass",
            width,
            height,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let sigma_px = 8.0;
        let with_glass = Output {
            glass: Some(Glass {
                target: &glass,
                sigma_px,
            }),
            ..output
        };
        let draw = |renderer: &mut Renderer| {
            let _ = render_on(renderer, &frame.as_source(), target, with_glass);
            read_rgba8(device, queue, &glass)
        };

        let bare = draw(renderer);
        let white = Picture::new(target.0, target.1, rect(4, 4, 16, 10), 255);
        set(renderer, Some(&white)).unwrap();
        let subtitled = draw(renderer);
        let scaled = read_rgba16f(device, queue, renderer.scaled_texture().unwrap());
        assert_glass_near(
            &subtitled,
            &reference_glass(&scaled, target, sigma_px),
            "glass",
        );
        assert_ne!(subtitled, bare, "glass");
    }
}
