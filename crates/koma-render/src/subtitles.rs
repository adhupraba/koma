//! The subtitle canvas the player hands over, and the texture the renderer keeps it in (step 6 design, section 6.6).

use std::num::NonZeroU64;

use crate::frame::RenderError;
use crate::layout::Rect;
use crate::renderer::{pass_timestamps, stage, texture_entry, uniform_buffer, uniform_entry};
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
    fn check(&self, max_side: u32) -> Result<(), RenderError> {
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

/// The smallest box holding both `a` and `b`, which lie inside one image.
fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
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
    /// The box of the texture that may be non-zero; it stays while the subtitles are hidden.
    held: Option<Rect>,
    /// `held` while an image with content is set.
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
            held: None,
            shown: None,
        }
    }

    /// Uploads the box that differs from what the texture holds; see [`crate::Renderer::set_subtitles`].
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
            self.shown = None;
            return Ok(());
        };
        let size = (image.width, image.height);
        if self
            .canvas
            .as_ref()
            .is_some_and(|canvas| canvas.size() != size)
        {
            self.canvas = None;
            self.held = None;
        }
        let canvas = self
            .canvas
            .get_or_insert_with(|| Canvas::new(device, &self.layout, &self.uniforms, size));
        // Every pixel outside `content` is zero in the image, so this box also erases the old content.
        let dirty = self.held.map_or(content, |held| union(held, content));
        let first = u64::from(dirty.y) * u64::from(image.width) + u64::from(dirty.x);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d {
                    x: dirty.x,
                    y: dirty.y,
                    z: 0,
                },
                ..canvas.texture.as_image_copy()
            },
            image.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: first * 4,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: dirty.width,
                height: dirty.height,
                depth_or_array_layers: 1,
            },
        );
        self.held = Some(content);
        self.shown = Some(content);
        Ok(())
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

impl Canvas {
    fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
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
    use crate::testing::{
        OwnedFrame, assert_glass_near, assert_image_near, device, linear_bt709_colour, read_rgba8,
        read_rgba16f, reference_glass, reference_with_subtitles, render_on, renderer,
    };

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn union_covers_both_boxes() {
        let (a, b) = (rect(2, 3, 4, 5), rect(1, 6, 2, 7));
        assert_eq!(union(a, b), rect(1, 3, 5, 10));
        assert_eq!(union(b, a), rect(1, 3, 5, 10));
        assert_eq!(union(a, a), a);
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

    fn held(renderer: &Renderer) -> (wgpu::Texture, Vec<u8>) {
        let (device, queue) = device();
        let texture = renderer.subtitles.texture().expect("a subtitle texture");
        let pixels = read_rgba8(device, queue, texture);
        (texture.clone(), pixels.into_flattened())
    }

    #[test]
    fn an_upload_erases_what_the_texture_held() {
        let (device, _) = device();
        let mut renderer = renderer();
        let first = Picture::new(8, 8, rect(1, 1, 2, 2), 10);
        let second = Picture::new(8, 8, rect(4, 5, 3, 2), 20);

        set(&mut renderer, Some(&first)).unwrap();
        assert_eq!(renderer.subtitles.shown(), first.content);
        let (texture, _) = held(&renderer);
        set(&mut renderer, Some(&second)).unwrap();
        assert_eq!(renderer.subtitles.shown(), second.content);
        let (reused, pixels) = held(&renderer);
        assert_eq!(pixels, second.bytes);
        assert_eq!(reused, texture, "the same size keeps its texture");

        // Hidden subtitles leave the texture's content, which the next upload must still erase.
        set(&mut renderer, Some(&first)).unwrap();
        set(&mut renderer, None).unwrap();
        assert_eq!(renderer.subtitles.shown(), None);
        set(&mut renderer, Some(&second)).unwrap();
        assert_eq!(held(&renderer).1, second.bytes);

        let mut nothing = Picture::new(8, 8, rect(0, 0, 8, 8), 50);
        nothing.content = None;
        set(&mut renderer, Some(&nothing)).unwrap();
        assert_eq!(renderer.subtitles.shown(), None);
        assert_eq!(held(&renderer).1, second.bytes, "nothing is uploaded");

        // Only the box around the old and new content is written: (7, 0) lies outside it.
        let mut corner = Picture::new(8, 8, rect(0, 0, 1, 1), 30);
        corner.put(7, 0, 99);
        set(&mut renderer, Some(&corner)).unwrap();
        assert_eq!(
            held(&renderer).1,
            Picture::new(8, 8, rect(0, 0, 1, 1), 30).bytes
        );

        // The box of the old size does not fit the smaller texture and must be forgotten with it.
        set(&mut renderer, Some(&second)).unwrap();
        let small = Picture::new(6, 4, rect(1, 1, 4, 2), 40);
        set(&mut renderer, Some(&small)).unwrap();
        let (texture, pixels) = held(&renderer);
        assert_eq!((texture.width(), texture.height()), (6, 4));
        assert_eq!(pixels, small.bytes);

        let mut broken = Picture::new(8, 8, rect(0, 0, 8, 8), 60);
        broken.bytes.pop();
        assert_eq!(
            set(&mut renderer, Some(&broken)),
            Err(RenderError::SubtitleImage)
        );
        assert_eq!(renderer.subtitles.shown(), small.content);
        let (kept, pixels) = held(&renderer);
        assert_eq!(kept, texture);
        assert_eq!(pixels, small.bytes);

        // A side beyond the device's limit is refused: creating that texture would be fatal.
        let side = device.limits().max_texture_dimension_2d + 1;
        for (width, height) in [(side, 1), (1, side)] {
            let oversized = Picture::new(width, height, rect(0, 0, 1, 1), 70);
            assert_eq!(
                set(&mut renderer, Some(&oversized)),
                Err(RenderError::SubtitleImage)
            );
        }
        assert_eq!(renderer.subtitles.shown(), small.content);
        assert_eq!(held(&renderer).0, texture);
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

    #[test]
    fn subtitles_match_the_reference() {
        // One renderer for every case, as an application keeps one.
        let mut renderer = renderer();
        let frame = ramp();
        let target = (24, 18);
        let output = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let plain = render_on(&mut renderer, &frame.as_source(), target, output);

        for (case, size, content) in [
            ("same size", (24, 18), rect(0, 0, 24, 18)),
            ("stretched", (16, 12), rect(0, 0, 16, 12)),
            ("shrunk", (30, 20), rect(0, 0, 30, 20)),
            ("small box", (24, 18), rect(5, 4, 6, 3)),
            ("small box stretched", (16, 12), rect(3, 2, 5, 4)),
        ] {
            let picture = canvas(size, content);
            set(&mut renderer, Some(&picture)).unwrap();
            let actual = render_on(&mut renderer, &frame.as_source(), target, output);
            let expected =
                reference_with_subtitles(&frame.as_source(), target, output, &picture.image());
            assert_image_near(&actual, &expected, case);
        }

        set(&mut renderer, None).unwrap();
        let cleared = render_on(&mut renderer, &frame.as_source(), target, output);
        assert_eq!(cleared, plain, "cleared");

        assert_glass_shows_subtitles(&mut renderer, &frame, target, output);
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
