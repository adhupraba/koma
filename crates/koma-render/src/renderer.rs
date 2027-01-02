//! GPU video renderer: converts planar YUV frames to linear BT.709, scales with letterboxing, and encodes for the
//! target texture (step 5 design, sections 5.3 and 5.4).

use std::num::NonZeroU64;
use std::time::Duration;

use koma_core::hw::{CropRect, SemiPlanarFormat};
use koma_core::{ColourDescription, HdrMetadata, PixelFormat};

use crate::ambient::{self, AMBIENT_SIZE};
use crate::colour::{self, Transfer};
use crate::device_select;
use crate::frame::{GpuFrame, RenderError, SemiPlanarFrame, SourceFrame};
use crate::glass::{self, GlassPasses, GlassPipelines};
use crate::interop::{self, GpuImportCache};
#[cfg(test)]
use crate::peak::{FrameStats, HISTOGRAM_BINS};
use crate::staging::Slot;
use crate::stats::Stats;
use crate::subtitle_staging::SubtitleSlot;
use crate::subtitles::{SubtitleImage, SubtitleLayer, SubtitlePipeline};
use crate::textures::{
    ActiveFrame, ConvertTargets, ConvertedTexture, PlanarTextures, PlaneFormat, ScalePasses,
    SemiPlanarKey, SemiPlanarTextures, SourceKey, SourceViews, TargetKey, TargetTextures,
    create_2d, stride_bytes,
};
use crate::tonemap::{self, Curve};
use crate::uniforms::{
    self, AMBIENT_SUM_SIZE, COMPRESSES_OFFSET, CONVERT_SIZE, CONVERT_TILE, OUTPUT_SIZE,
    OutputEncoding, SCALE_SIZE, STATS_OFFSET, TONEMAP_OFFSET, sample_scale_for_semi_planar,
};

/// Size of each chunk of the staging belt that writes the uniforms of a draw (step 5 design, section 7.7).
const BELT_CHUNK_BYTES: u64 = 4096;

/// Width and height of an ambient sum workgroup, in cells; it divides both sides of [`AMBIENT_SIZE`].
const AMBIENT_GROUP: u32 = 8;

/// Workgroups of the ambient sum pass across and down: one invocation per cell.
const AMBIENT_GROUPS: (u32, u32) = (6, 3);
const _: () = assert!(AMBIENT_GROUPS.0 * AMBIENT_GROUP == AMBIENT_SIZE.0);
const _: () = assert!(AMBIENT_GROUPS.1 * AMBIENT_GROUP == AMBIENT_SIZE.1);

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

/// What a draw shows, as the player saw it (step 5 design, section 7.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameTiming {
    /// Whether this draw shows another frame than the draw before (`koma_player::Picture::fresh`).
    pub new: bool,
    /// Whether the player's epoch moved since the frame before (a new film, a seek or a restart).
    pub discontinuity: bool,
    /// The media time since the frame shown before, within one epoch.
    pub elapsed: Duration,
}

impl FrameTiming {
    /// A draw that repeats the frame on screen.
    pub const REPEAT: FrameTiming = FrameTiming {
        new: false,
        discontinuity: false,
        elapsed: Duration::ZERO,
    };
}

/// The frosted glass backdrop a draw also renders into a caller texture (step 5 design, section 7.7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass<'a> {
    /// The texture that receives the blurred backdrop: `Rgba8Unorm`, [`crate::glass_size`] of the draw's target, with
    /// `RENDER_ATTACHMENT | TEXTURE_BINDING` usage.
    pub target: &'a wgpu::Texture,
    /// The blur's standard deviation, in physical pixels of the target (clamped to 0 to 96: 24 quarter-size pixels).
    pub sigma_px: f32,
}

/// Parameters controlling how [`Renderer::draw`] produces the target picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output<'a> {
    /// Resampling filter for scaling to the letterbox rectangle.
    pub scaler: Scaler,
    /// Transfer encoding of the target texture.
    pub encoding: Encoding,
    /// The ambient glow level, from 0 (off) to 1.
    pub ambient: f32,
    /// The glass backdrop to render as well, into a texture of [`crate::glass_size`] of the target.
    pub glass: Option<Glass<'a>>,
    /// Whether PQ frames are tone mapped for the measured scene peak instead of the stream's static peak; a
    /// development switch, the player always passes `true`.
    pub dynamic_peak: bool,
    /// What this draw shows, as the player saw it.
    pub frame: FrameTiming,
}

impl Output<'static> {
    /// The plain picture: no ambient glow, no glass, dynamic peak on, and a repeated frame.
    #[must_use]
    pub const fn new(scaler: Scaler, encoding: Encoding) -> Self {
        Self {
            scaler,
            encoding,
            ambient: 0.0,
            glass: None,
            dynamic_peak: true,
            frame: FrameTiming::REPEAT,
        }
    }
}

/// How a frame's light is tone mapped: its transfer and the static peak its metadata states.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tone {
    pub(crate) transfer: Transfer,
    pub(crate) static_peak: f64,
}

impl Tone {
    /// The tone curve with PQ mapped for a source peak of `pq_peak` cd/m²; HLG keeps its fixed 1000 cd/m² curve and
    /// SDR transfers have none.
    pub(crate) fn curve(self, pq_peak: f64) -> Option<Curve> {
        match self.transfer {
            Transfer::Pq => Some(Curve::new(pq_peak)),
            Transfer::Hlg => Some(Curve::new(1000.0)),
            Transfer::Bt1886 | Transfer::Srgb | Transfer::Linear => None,
        }
    }
}

/// Number of timestamp query slots written by [`Renderer::draw_timed`]: begin and end for convert, scale, output, the
/// ambient sum, the glass and the subtitle passes. A pass that does not run still writes its pair.
pub const TIMESTAMP_COUNT: u32 = 12;

/// What a convert pass gathers besides the converted picture.
#[derive(Clone, Copy)]
pub(crate) struct ConvertWork {
    /// Count the PQ histogram into a readback slot, when one is free.
    pub(crate) count: bool,
    /// Remake the ambient copy: sum it in the convert pass or read the converted picture, then run the sum pass.
    pub(crate) ambient: bool,
}

/// Which convert pipeline a draw runs.
#[derive(Clone, Copy)]
pub(crate) enum ConvertPipeline {
    Planar,
    SemiPlanar,
}

#[derive(Clone, Copy)]
enum ActiveSource {
    Planar(ActiveFrame, Tone),
    SemiPlanar(ActiveFrame, Tone),
}

/// Owns the GPU pipelines, uniform buffers, and pooled textures for rendering video frames.
pub struct Renderer {
    convert_pipeline: wgpu::ComputePipeline,
    convert_layout: wgpu::BindGroupLayout,
    convert_semi_pipeline: wgpu::ComputePipeline,
    pub(crate) convert_semi_layout: wgpu::BindGroupLayout,
    /// Group 1 of both convert pipelines: the storage view of the converted texture and the histogram.
    convert_target_layout: wgpu::BindGroupLayout,
    pub(crate) convert_uniforms: wgpu::Buffer,
    scale_pipeline: wgpu::RenderPipeline,
    scale_layout: wgpu::BindGroupLayout,
    output_pipeline: wgpu::RenderPipeline,
    output_layout: wgpu::BindGroupLayout,
    output_uniforms: wgpu::Buffer,
    ambient_sum_pipeline: wgpu::ComputePipeline,
    ambient_sum_layout: wgpu::BindGroupLayout,
    glass: GlassPasses,
    pub(crate) subtitles: SubtitleLayer,
    /// The 48 × 24 `Rgba16Float` ambient copy, made once with the renderer.
    #[cfg(test)]
    ambient: wgpu::Texture,
    ambient_view: wgpu::TextureView,
    /// Whether the ambient copy may not show the picture: a frame was uploaded or the glow was off since it was made.
    ambient_stale: bool,
    belt: wgpu::util::StagingBelt,
    stats: Stats,
    active: Option<ActiveSource>,
    planar: Option<PlanarTextures>,
    semi_planar: Option<SemiPlanarTextures>,
    pub(crate) converted: Option<ConvertedTexture>,
    target: Option<TargetTextures>,
    pub(crate) gpu_cache: GpuImportCache,
}

/// The compiled passes of a [`Renderer`]: shaders, pipelines, bind group layouts and the sampler, with no state of
/// their own. A clone shares the compiled objects, so renderers on one device can reuse them.
#[derive(Clone)]
pub(crate) struct Pipelines {
    convert_pipeline: wgpu::ComputePipeline,
    convert_layout: wgpu::BindGroupLayout,
    convert_semi_pipeline: wgpu::ComputePipeline,
    convert_semi_layout: wgpu::BindGroupLayout,
    convert_target_layout: wgpu::BindGroupLayout,
    scale_pipeline: wgpu::RenderPipeline,
    scale_layout: wgpu::BindGroupLayout,
    output_pipeline: wgpu::RenderPipeline,
    output_layout: wgpu::BindGroupLayout,
    ambient_sum_pipeline: wgpu::ComputePipeline,
    ambient_sum_layout: wgpu::BindGroupLayout,
    glass: GlassPipelines,
    subtitles: SubtitlePipeline,
}

impl Pipelines {
    /// Compiles every pass for `device`.
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let unfilterable = wgpu::TextureSampleType::Float { filterable: false };
        let convert_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koma convert layout"),
            entries: &[
                uniform_entry(0, CONVERT_SIZE, compute),
                texture_entry(1, wgpu::TextureSampleType::Uint, compute),
                texture_entry(2, wgpu::TextureSampleType::Uint, compute),
                texture_entry(3, wgpu::TextureSampleType::Uint, compute),
            ],
        });
        let convert_target_layout = convert_target_layout(device);
        let convert_pipeline = compute_pipeline(
            device,
            "koma convert",
            [&convert_layout, &convert_target_layout],
            include_str!("shaders/convert.wgsl"),
        );
        let (ambient_sum_layout, ambient_sum_pipeline) = ambient_sum_pipeline(device);
        let convert_semi_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("koma convert semi layout"),
                entries: &[
                    uniform_entry(0, CONVERT_SIZE, compute),
                    texture_entry(1, unfilterable, compute),
                    texture_entry(2, unfilterable, compute),
                ],
            });
        let convert_semi_pipeline = compute_pipeline(
            device,
            "koma convert semi",
            [&convert_semi_layout, &convert_target_layout],
            include_str!("shaders/convert_semi.wgsl"),
        );
        let fragment = wgpu::ShaderStages::FRAGMENT;

        let scale_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koma scale layout"),
            entries: &[
                uniform_entry(0, SCALE_SIZE, fragment),
                texture_entry(1, unfilterable, fragment),
                texture_entry(2, unfilterable, fragment),
            ],
        });
        let scale_pipeline = fullscreen_pipeline(
            device,
            "koma scale",
            &scale_layout,
            include_str!("shaders/scale.wgsl"),
            wgpu::TextureFormat::Rgba16Float,
        );

        let output_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("koma output layout"),
            entries: &[
                uniform_entry(0, OUTPUT_SIZE, fragment),
                texture_entry(1, unfilterable, fragment),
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
            convert_semi_pipeline,
            convert_semi_layout,
            convert_target_layout,
            scale_pipeline,
            scale_layout,
            output_pipeline,
            output_layout,
            ambient_sum_pipeline,
            ambient_sum_layout,
            glass: GlassPipelines::new(device),
            subtitles: SubtitlePipeline::new(device),
        }
    }
}

impl Renderer {
    /// Builds the rendering pipelines and layouts once for `device`.
    #[must_use]
    pub fn new(device: &wgpu::Device) -> Self {
        Self::with_pipelines(device, Pipelines::new(device))
    }

    /// A renderer with its own buffers, textures and state that draws with `pipelines`, compiled for `device`.
    pub(crate) fn with_pipelines(device: &wgpu::Device, pipelines: Pipelines) -> Self {
        let Pipelines {
            convert_pipeline,
            convert_layout,
            convert_semi_pipeline,
            convert_semi_layout,
            convert_target_layout,
            scale_pipeline,
            scale_layout,
            output_pipeline,
            output_layout,
            ambient_sum_pipeline,
            ambient_sum_layout,
            glass,
            subtitles,
        } = pipelines;
        let ambient = ambient_copy(device);
        let ambient_view = ambient.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            convert_pipeline,
            convert_layout,
            convert_semi_pipeline,
            convert_semi_layout,
            convert_target_layout,
            convert_uniforms: uniform_buffer(device, "koma convert uniforms", CONVERT_SIZE),
            scale_pipeline,
            scale_layout,
            output_pipeline,
            output_layout,
            output_uniforms: uniform_buffer(device, "koma output uniforms", OUTPUT_SIZE),
            ambient_sum_pipeline,
            ambient_sum_layout,
            glass: GlassPasses::new(device, glass),
            subtitles: SubtitleLayer::new(device, subtitles),
            #[cfg(test)]
            ambient,
            ambient_view,
            ambient_stale: true,
            belt: wgpu::util::StagingBelt::new(device.clone(), BELT_CHUNK_BYTES),
            stats: Stats::new(device),
            active: None,
            planar: None,
            semi_planar: None,
            converted: None,
            target: None,
            gpu_cache: GpuImportCache::new(),
        }
    }

    /// Lets go of the film: the picture that was uploaded, every imported hardware surface and the subtitles, shown or
    /// waiting. The next [`Renderer::draw`] clears to black. Call it before the decoder of the film frees its frame pool.
    ///
    /// The pipelines, the buffers and the textures that hold uploaded planes stay for the next film.
    pub fn forget_film(&mut self) {
        self.active = None;
        self.gpu_cache.clear();
        self.subtitles.forget();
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
        self.active = None;
        let info =
            PlaneFormat::from_pixel_format(frame.format).ok_or(RenderError::UnsupportedFormat)?;
        frame.check()?;

        let key = SourceKey {
            width: frame.width,
            height: frame.height,
            format: frame.format,
        };
        self.ensure_converted(device, (frame.width, frame.height));
        self.ambient_stale = true;
        let textures = PlanarTextures::ensure(
            &mut self.planar,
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

        let (bytes, tone) = pack_convert_uniforms(frame, info);
        queue.write_buffer(&self.convert_uniforms, 0, &bytes);
        self.stats.stream(tone, (frame.width, frame.height));
        self.active = Some(ActiveSource::Planar(
            ActiveFrame {
                width: frame.width,
                height: frame.height,
                sample_aspect: frame.sample_aspect,
            },
            tone,
        ));
        Ok(())
    }

    /// Validates and uploads a semi-planar 4:2:0 (`NV12` or `P010`) frame with explicit coded dimensions and crop.
    ///
    /// Uploading [`SemiPlanarFormat::P010`] requires [`wgpu::Features::TEXTURE_FORMAT_16BIT_NORM`] on `device`.
    /// On validation failure, forgets any previously uploaded frame so the next [`Renderer::draw`] clears to black.
    ///
    /// # Errors
    /// Returns [`RenderError::PlaneMismatch`] when [`SemiPlanarFrame::check`] fails.
    pub fn upload_semi_planar(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &SemiPlanarFrame<'_>,
    ) -> Result<(), RenderError> {
        self.active = None;
        frame.check()?;

        let key = SemiPlanarKey {
            coded_width: frame.coded_width,
            coded_height: frame.coded_height,
            format: frame.format,
        };
        self.ensure_converted(device, (frame.crop.width, frame.crop.height));
        self.ambient_stale = true;
        let textures = SemiPlanarTextures::ensure(
            &mut self.semi_planar,
            device,
            &self.convert_semi_layout,
            &self.convert_uniforms,
            key,
        );
        let y_bpr = (textures.y_size.1 > 1).then(|| stride_bytes(frame.y_plane.stride));
        queue.write_texture(
            textures.y_plane.as_image_copy(),
            frame.y_plane.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: y_bpr,
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: textures.y_size.0,
                height: textures.y_size.1,
                depth_or_array_layers: 1,
            },
        );
        let uv_bpr = (textures.uv_size.1 > 1).then(|| stride_bytes(frame.uv_plane.stride));
        queue.write_texture(
            textures.uv_plane.as_image_copy(),
            frame.uv_plane.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: uv_bpr,
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: textures.uv_size.0,
                height: textures.uv_size.1,
                depth_or_array_layers: 1,
            },
        );

        let (bytes, tone) =
            pack_semi_planar_convert_uniforms(frame.format, frame.crop, frame.colour, &frame.hdr);
        queue.write_buffer(&self.convert_uniforms, 0, &bytes);
        self.stats
            .stream(tone, (frame.crop.width, frame.crop.height));
        self.active = Some(ActiveSource::SemiPlanar(
            ActiveFrame {
                width: frame.crop.width,
                height: frame.crop.height,
                sample_aspect: frame.sample_aspect,
            },
            tone,
        ));
        Ok(())
    }

    /// Records the buffer-to-texture copies for a pre-staged frame into `encoder` and schedules the staging buffer to
    /// re-map and return to its [`crate::Staging`] ring once the submission finishes.
    ///
    /// The caller must submit `encoder` for the picture to be uploaded. The slot returns to its ring after that
    /// submission finishes (poll or submit later work), or when the encoder is dropped.
    pub fn upload_staged(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        slot: Slot,
    ) {
        let Slot { buffer, meta } = slot;
        let key = SourceKey {
            width: meta.width,
            height: meta.height,
            format: meta.format,
        };
        self.ensure_converted(device, (meta.width, meta.height));
        self.ambient_stale = true;
        let textures = PlanarTextures::ensure(
            &mut self.planar,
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
                    buffer: buffer.buffer(),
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
        buffer.return_on_submit(encoder);
        let tone = Tone {
            transfer: meta.transfer,
            static_peak: meta.static_peak,
        };
        self.stats.stream(tone, (meta.width, meta.height));
        self.active = Some(ActiveSource::Planar(
            ActiveFrame {
                width: meta.width,
                height: meta.height,
                sample_aspect: meta.sample_aspect,
            },
            tone,
        ));
    }

    /// Takes the subtitles to show over the picture until the next call; `None`, or an image without content, shows
    /// none. The next draw blends them over the picture. The upload is the content box and a border of two pixels, copied
    /// on this thread, so call this when the subtitles change rather than on every draw. For a large box, stage the image
    /// on another thread and use [`Renderer::set_subtitles_staged`].
    ///
    /// Submit the encoder of an earlier draw first: the upload runs before any encoder submitted after this call, so the
    /// copy of a staged image recorded in one would overwrite it.
    ///
    /// # Errors
    /// Returns [`RenderError::SubtitleImage`] when the image has a zero side or one above the device's
    /// `max_texture_dimension_2d`, a byte length other than `width * height * 4`, or a content box that is empty or
    /// leaves it; the subtitles are then unchanged.
    pub fn set_subtitles(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: Option<&SubtitleImage<'_>>,
    ) -> Result<(), RenderError> {
        self.subtitles.set(device, queue, image)
    }

    /// Takes the staged subtitles to show over the picture until the next call of this or of
    /// [`Renderer::set_subtitles`]. `slot` comes from a [`crate::SubtitleStaging`] on `device`.
    ///
    /// The next draw that shows a picture copies the image into the subtitle texture, just before the subtitle pass; until
    /// then the image waits, and newer subtitles replace it. Its buffer returns to the ring once that draw's submission
    /// has finished and a later submit or poll has run wgpu's callbacks.
    ///
    /// The encoder of that draw must be submitted. If it is dropped, its buffer returns to the ring but the texture
    /// does not hold these subtitles, so give them again. [`Renderer::draw_gpu`] hides the subtitles when it fails after it
    /// recorded the copy.
    pub fn set_subtitles_staged(&mut self, device: &wgpu::Device, slot: SubtitleSlot) {
        self.subtitles.set_staged(device, slot);
    }

    /// Whether there are subtitles to show, drawn already or staged for the next draw. After a failed
    /// [`Renderer::draw_gpu`], `false` means that they have to be given again, if there are any.
    #[must_use]
    pub fn has_subtitles(&self) -> bool {
        self.subtitles.shown().is_some()
    }

    /// Records the rendering passes for the last uploaded frame into `encoder`, targeting `target`.
    ///
    /// When no frame is uploaded (or the last [`Renderer::upload`] failed), clears `target` (and the glass texture) to
    /// opaque black. With `output.glass`, the blurred backdrop is rendered into its texture as well (step 5 design,
    /// section 7.6).
    ///
    /// The uniforms that change per draw (the tone curve, the scale passes and the subtitle pass's canvas-to-target
    /// ratio) are written through `encoder`, so a paused picture redraws with new settings; their staging chunks return
    /// once `encoder` is submitted.
    ///
    /// # Errors
    /// Returns [`RenderError::UnsupportedFormat`] when `target`'s format does not match the requested output, or
    /// [`RenderError::GlassTarget`] when the glass texture's size, format or usage does not suit `target`; nothing is
    /// recorded then.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        output: Output<'_>,
    ) -> Result<(), RenderError> {
        let _ = self.draw_inner(device, encoder, target, output, None)?;
        Ok(())
    }

    /// Records the same rendering passes as [`Renderer::draw`], writing [`TIMESTAMP_COUNT`] GPU timestamps into
    /// `query_set` (indices `0..2` convert, `2..4` scale, `4..6` output, `6..8` ambient sum, `8..10` glass,
    /// `10..12` subtitles; a pass that does not run still writes its pair).
    ///
    /// Returns `Ok(true)` when the passes ran and wrote all [`TIMESTAMP_COUNT`] timestamps, or `Ok(false)` when
    /// no frame is uploaded (in which case `target` is cleared to opaque black and no timestamps are written, so the
    /// caller must not resolve `query_set`).
    ///
    /// Requires [`wgpu::Features::TIMESTAMP_QUERY`] on `device`.
    ///
    /// # Errors
    /// Same as [`Renderer::draw`].
    pub fn draw_timed(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        output: Output<'_>,
        query_set: &wgpu::QuerySet,
    ) -> Result<bool, RenderError> {
        self.draw_inner(device, encoder, target, output, Some(query_set))
    }

    /// Imports (cached by `(pool_id, handle)`), synchronises, renders, and submits a zero-copy hardware
    /// [`GpuFrame`] into `target`.
    ///
    /// Returns the [`wgpu::SubmissionIndex`] of the submitted GPU work; the caller must keep the underlying
    /// decoder frame alive until that submission completes (for example via `queue.on_submitted_work_done`).
    ///
    /// # Errors
    /// - [`RenderError::UnsupportedFormat`] when `target`'s format does not match `output.encoding`.
    /// - [`RenderError::GlassTarget`] when the glass texture's size, format or usage does not suit `target`; the
    ///   renderer is left as it was.
    /// - [`RenderError::PlaneMismatch`] when the surface's visible crop does not fit inside its coded dimensions.
    /// - [`RenderError::HardwareImport`] when the surface cannot be imported or synchronised on `device`.
    ///
    /// When the failed draw had already taken staged subtitles, their buffer returns to the ring and none are shown until
    /// they are given again.
    pub fn draw_gpu(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &GpuFrame<'_>,
        target: &wgpu::Texture,
        output: Output<'_>,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        self.draw_gpu_inner(device, queue, frame, target, output, None)
    }

    /// Records and submits the same zero-copy hardware rendering passes as [`Renderer::draw_gpu`], writing
    /// [`TIMESTAMP_COUNT`] GPU timestamps into `query_set` (the same indices as [`Renderer::draw_timed`]).
    ///
    /// Requires [`wgpu::Features::TIMESTAMP_QUERY`] on `device`.
    ///
    /// # Errors
    /// Same as [`Renderer::draw_gpu`].
    pub fn draw_gpu_timed(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &GpuFrame<'_>,
        target: &wgpu::Texture,
        output: Output<'_>,
        query_set: &wgpu::QuerySet,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        self.draw_gpu_inner(device, queue, frame, target, output, Some(query_set))
    }

    fn draw_gpu_inner(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &GpuFrame<'_>,
        target: &wgpu::Texture,
        output: Output<'_>,
        timestamps: Option<&wgpu::QuerySet>,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        glass::check(output.glass, target)?;
        self.active = None;
        let Encoding::Srgb8 = output.encoding;
        let crop = frame.surface.crop();
        device_select::validate_gpu_draw_inputs(target.format(), frame.surface.coded_size(), crop)?;
        self.ensure_converted(device, (crop.width, crop.height));
        let (bytes, tone) = pack_semi_planar_convert_uniforms(
            frame.surface.format(),
            crop,
            frame.colour,
            &frame.hdr,
        );
        self.stats.stream(tone, (crop.width, crop.height));
        let work = ConvertWork {
            count: self
                .stats
                .begin_draw(device, tone, output.frame, output.dynamic_peak),
            ambient: self.ambient_work(&output),
        };
        let curve = self.draw_curve(tone, output.dynamic_peak);
        let bytes = uniforms::with_tone(bytes, curve.as_ref());
        self.submit_gpu_draw(|renderer| {
            interop::draw_gpu_surface(
                renderer, device, queue, frame, target, output, &bytes, work, timestamps,
            )
        })
    }

    /// Runs `draw`, which records and submits a hardware frame's passes. An error means nothing was submitted, so
    /// neither the ambient copy nor the staged subtitles were written.
    pub(crate) fn submit_gpu_draw(
        &mut self,
        draw: impl FnOnce(&mut Self) -> Result<wgpu::SubmissionIndex, RenderError>,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        let had_pending = self.subtitles.has_pending();
        draw(self).inspect_err(|_| {
            self.ambient_stale = true;
            self.subtitles.draw_failed(had_pending);
        })
    }

    fn draw_inner(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        output: Output<'_>,
        timestamps: Option<&wgpu::QuerySet>,
    ) -> Result<bool, RenderError> {
        let Encoding::Srgb8 = output.encoding;
        if target.format() != wgpu::TextureFormat::Rgba8Unorm {
            return Err(RenderError::UnsupportedFormat);
        }
        glass::check(output.glass, target)?;
        let Some(active) = self.active else {
            clear_black(encoder, target);
            if let Some(glass) = output.glass {
                clear_black(encoder, glass.target);
            }
            return Ok(false);
        };
        let (ActiveSource::Planar(_, tone) | ActiveSource::SemiPlanar(_, tone)) = active;
        let work = ConvertWork {
            count: self
                .stats
                .begin_draw(device, tone, output.frame, output.dynamic_peak),
            ambient: self.ambient_work(&output),
        };
        let curve = self.draw_curve(tone, output.dynamic_peak);
        let tonemap = uniforms::tonemap_block(curve.as_ref());
        self.stage_convert(encoder, TONEMAP_OFFSET, &tonemap);
        let compresses = uniforms::compresses_word(curve.as_ref());
        self.stage_convert(encoder, COMPRESSES_OFFSET, &compresses);

        let (frame, pipeline, bind_group) = match active {
            ActiveSource::Planar(frame, _) => {
                #[allow(clippy::expect_used)] // invariant: ActiveSource::Planar sets self.planar
                let planar = self
                    .planar
                    .as_ref()
                    .expect("invariant: planar textures exist");
                (
                    frame,
                    ConvertPipeline::Planar,
                    planar.convert_bind_group.clone(),
                )
            }
            ActiveSource::SemiPlanar(frame, _) => {
                #[allow(clippy::expect_used)]
                // invariant: ActiveSource::SemiPlanar sets self.semi_planar
                let semi = self
                    .semi_planar
                    .as_ref()
                    .expect("invariant: semi-planar textures exist");
                (
                    frame,
                    ConvertPipeline::SemiPlanar,
                    semi.convert_bind_group.clone(),
                )
            }
        };
        let converted_generation =
            self.run_convert(encoder, pipeline, &bind_group, work, timestamps);
        self.scale_and_output(
            device,
            encoder,
            target,
            output,
            frame,
            converted_generation,
            timestamps,
        );
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)] // internal pass helper sharing scale + output across draw and draw_gpu
    pub(crate) fn scale_and_output(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        output: Output<'_>,
        frame: ActiveFrame,
        source_generation: u64,
        timestamps: Option<&wgpu::QuerySet>,
    ) {
        #[allow(clippy::expect_used)]
        // invariant: caller ensured self.converted before scale_and_output
        let views = SourceViews {
            converted: &self
                .converted
                .as_ref()
                .expect("invariant: converted texture exists")
                .view,
            ambient: &self.ambient_view,
        };
        let target_key = TargetKey {
            src_size: (frame.width, frame.height),
            sample_aspect: frame.sample_aspect,
            target_size: (target.width(), target.height()),
            scaler: output.scaler,
            source_generation,
        };
        let target_tex = TargetTextures::ensure(
            &mut self.target,
            device,
            &self.scale_layout,
            &self.output_layout,
            &self.output_uniforms,
            views,
            target_key,
        );
        let glow = uniforms::glow_block(
            ambient::level(output.ambient),
            (target.width(), target.height()),
        );
        record_scale(
            &mut self.belt,
            encoder,
            &self.scale_pipeline,
            &*target_tex,
            glow,
            timestamps,
        );
        let size = (target.width(), target.height());
        self.subtitles.copy_pending(encoder);
        if let Some(drawable) = self.subtitles.drawable(size) {
            self.subtitles.record(
                drawable,
                &mut self.belt,
                encoder,
                &target_tex.scaled_view,
                size,
                timestamps,
            );
        } else {
            skipped_pass(
                encoder,
                "koma subtitles (skipped)",
                compute_timestamps(timestamps, 10),
            );
        }

        let Encoding::Srgb8 = output.encoding;
        stage(
            &mut self.belt,
            encoder,
            &self.output_uniforms,
            0,
            &uniforms::output_uniforms(OutputEncoding::Srgb8),
        );
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
        run_fullscreen_pass(
            encoder,
            "koma output",
            &target_view,
            &self.output_pipeline,
            &target_tex.output_bind_group,
            pass_timestamps(timestamps, Some(4), Some(5)),
        );
        if let Some(glass) = output.glass {
            let size = (target.width(), target.height());
            let textures = target_tex
                .glass
                .get_or_insert_with(|| self.glass.textures(device, &target_tex.scaled_view, size));
            self.glass
                .record(&mut self.belt, encoder, textures, glass, timestamps);
        } else {
            skipped_pass(
                encoder,
                "koma glass (skipped)",
                compute_timestamps(timestamps, 8),
            );
        }
        self.belt.finish_and_recall_on_submit(encoder);
    }

    /// Records the convert pass from `bind_group`'s planes into the converted texture, counting the PQ histogram
    /// into a readback slot when `work.count` is set and a slot is free, then remakes the ambient copy when
    /// `work.ambient` is set; returns the converted texture's generation.
    pub(crate) fn run_convert(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: ConvertPipeline,
        bind_group: &wgpu::BindGroup,
        work: ConvertWork,
        timestamps: Option<&wgpu::QuerySet>,
    ) -> u64 {
        let slot = if work.count {
            self.stats.acquire()
        } else {
            None
        };
        #[allow(clippy::expect_used)]
        // invariant: every upload and draw_gpu ensures self.converted first
        let converted = self
            .converted
            .as_ref()
            .expect("invariant: converted texture exists for active frame");
        let (width, height) = converted.size;
        stage(
            &mut self.belt,
            encoder,
            &self.convert_uniforms,
            STATS_OFFSET,
            &uniforms::stats_block(
                slot.is_some(),
                work.ambient && ambient::sums_in_convert(converted.size),
                width,
            ),
        );
        if slot.is_some() {
            encoder.clear_buffer(self.stats.histogram(), 0, None);
        }
        let pipeline = match pipeline {
            ConvertPipeline::Planar => &self.convert_pipeline,
            ConvertPipeline::SemiPlanar => &self.convert_semi_pipeline,
        };
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("koma convert"),
                timestamp_writes: compute_timestamps(timestamps, 0),
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.set_bind_group(1, &converted.bind_group, &[]);
            pass.dispatch_workgroups(
                width.div_ceil(CONVERT_TILE),
                height.div_ceil(CONVERT_TILE),
                1,
            );
        }
        if work.ambient {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("koma ambient sum"),
                timestamp_writes: compute_timestamps(timestamps, 6),
            });
            pass.set_pipeline(&self.ambient_sum_pipeline);
            pass.set_bind_group(0, &converted.sum_bind_group, &[]);
            pass.dispatch_workgroups(AMBIENT_GROUPS.0, AMBIENT_GROUPS.1, 1);
        } else {
            skipped_pass(
                encoder,
                "koma ambient sum (skipped)",
                compute_timestamps(timestamps, 6),
            );
        }
        if let Some(slot) = slot {
            self.stats.read_back(encoder, slot);
        }
        converted.generation
    }

    /// Whether a draw should follow even if no new frame arrives: a histogram counted by an earlier draw has not been
    /// applied yet, so a paused picture would show the tracked curve one draw later (step 5 design, section 7.4).
    #[must_use]
    pub fn wants_redraw(&self) -> bool {
        self.stats.wants_redraw()
    }

    /// Whether this draw remakes the ambient copy (step 5 design, section 7.5): the glow is on and the copy is out of
    /// date or the frame is new. While the glow is off the copy counts as out of date, so switching it on remakes it.
    fn ambient_work(&mut self, output: &Output<'_>) -> bool {
        let on = ambient::glow_on(ambient::level(output.ambient));
        let remake = ambient::copy_needed(on, self.ambient_stale, output.frame.new);
        self.ambient_stale = !on;
        remake
    }

    /// Makes sure the converted texture, its partial sums and bind groups exist for `size`.
    fn ensure_converted(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        let targets = ConvertTargets {
            target_layout: &self.convert_target_layout,
            sum_layout: &self.ambient_sum_layout,
            histogram: self.stats.histogram(),
            ambient_view: &self.ambient_view,
        };
        let _ = ConvertedTexture::ensure(&mut self.converted, device, size, &targets);
    }

    /// The tone curve of a draw: PQ follows the tracked scene peak when `dynamic_peak` is on (step 5 design,
    /// section 7.3), otherwise the frame's static peak.
    fn draw_curve(&self, tone: Tone, dynamic_peak: bool) -> Option<Curve> {
        let peak = if dynamic_peak {
            self.stats.peak()
        } else {
            tone.static_peak
        };
        tone.curve(peak)
    }

    /// Writes `bytes` into the convert uniforms at `offset` through the staging belt on `encoder`.
    pub(crate) fn stage_convert(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        offset: usize,
        bytes: &[u8],
    ) {
        stage(
            &mut self.belt,
            encoder,
            &self.convert_uniforms,
            offset,
            bytes,
        );
    }

    /// Moves the scene peak tracker as the GPU statistics of Task 4 will.
    #[cfg(test)]
    pub(crate) fn feed_stats_for_test(&mut self, stats: FrameStats, elapsed: Duration) {
        self.stats.feed_for_test(stats, elapsed);
    }

    /// The source peak a dynamic draw would use now.
    #[cfg(test)]
    pub(crate) fn tone_peak_for_test(&self) -> f64 {
        self.stats.peak()
    }

    /// The storage histogram as the last counted convert pass left it.
    #[cfg(test)]
    pub(crate) fn histogram_for_test(&self) -> [u32; HISTOGRAM_BINS] {
        let (device, queue) = crate::testing::device();
        self.stats.histogram_for_test(device, queue)
    }

    /// The number of readback slots whose counts are awaited.
    #[cfg(test)]
    pub(crate) fn awaited_for_test(&self) -> usize {
        self.stats.awaited_for_test()
    }

    /// The 48 × 24 ambient copy.
    #[cfg(test)]
    pub(crate) fn ambient_copy_for_test(&self) -> &wgpu::Texture {
        &self.ambient
    }

    /// The ambient partial sums of the converted texture, as the last convert pass that summed left them.
    #[cfg(test)]
    pub(crate) fn partial_sums_for_test(&self) -> Vec<u32> {
        let (device, queue) = crate::testing::device();
        let converted = self.converted.as_ref().expect("converted texture exists");
        crate::testing::read_words(device, queue, &converted.partials)
    }

    #[cfg(test)]
    pub(crate) fn converted_texture(&self) -> Option<&wgpu::Texture> {
        self.converted.as_ref().map(|c| &c.texture)
    }

    #[cfg(test)]
    pub(crate) fn planar_y_texture(&self) -> Option<&wgpu::Texture> {
        self.planar.as_ref().map(|p| &p.planes[0])
    }

    #[cfg(test)]
    pub(crate) fn semi_planar_y_texture(&self) -> Option<&wgpu::Texture> {
        self.semi_planar.as_ref().map(|s| &s.y_plane)
    }

    #[cfg(test)]
    pub(crate) fn scaled_texture(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|t| &t.scaled)
    }
}

/// Packs the convert uniforms of a planar frame with its static tone curve, and returns its [`Tone`].
pub(crate) fn pack_convert_uniforms(
    frame: &SourceFrame<'_>,
    info: PlaneFormat,
) -> ([u8; CONVERT_SIZE], Tone) {
    let resolved = colour::resolve(&frame.colour, frame.format, frame.width, frame.height);
    let tone = Tone {
        transfer: resolved.transfer,
        static_peak: tonemap::source_peak(&frame.hdr),
    };
    let bytes = uniforms::convert_uniforms(
        &resolved,
        info.bits,
        info.chroma_shift,
        tone.curve(tone.static_peak).as_ref(),
        CropRect::full(frame.width, frame.height),
        1.0,
    );
    (bytes, tone)
}

pub(crate) fn pack_semi_planar_convert_uniforms(
    format: SemiPlanarFormat,
    crop: CropRect,
    colour: ColourDescription,
    hdr: &HdrMetadata,
) -> ([u8; CONVERT_SIZE], Tone) {
    let pixel_format = match format {
        SemiPlanarFormat::Nv12 => PixelFormat::Yuv420p,
        SemiPlanarFormat::P010 => PixelFormat::Yuv420p10,
    };
    let resolved = colour::resolve(&colour, pixel_format, crop.width, crop.height);
    let tone = Tone {
        transfer: resolved.transfer,
        static_peak: tonemap::source_peak(hdr),
    };
    let bytes = uniforms::convert_uniforms(
        &resolved,
        format.bit_depth(),
        (1, 1),
        tone.curve(tone.static_peak).as_ref(),
        crop,
        sample_scale_for_semi_planar(format),
    );
    (bytes, tone)
}

/// Writes `bytes` into `buffer` at `offset` through `belt` on `encoder` (step 5 design, section 7.7).
pub(crate) fn stage(
    belt: &mut wgpu::util::StagingBelt,
    encoder: &mut wgpu::CommandEncoder,
    buffer: &wgpu::Buffer,
    offset: usize,
    bytes: &[u8],
) {
    #[allow(clippy::expect_used)] // invariant: every staged uniform field holds at least one word
    let size = wgpu::BufferSize::new(bytes.len() as u64)
        .expect("invariant: staged uniform bytes are not empty");
    belt.write_buffer(encoder, buffer, offset as u64, size)
        .copy_from_slice(bytes);
}

/// Writes each scale pass's uniforms, with the draw's `glow` vector where the bars are drawn, and records the passes.
fn record_scale(
    belt: &mut wgpu::util::StagingBelt,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    target_tex: &TargetTextures,
    glow: [u8; 16],
    timestamps: Option<&wgpu::QuerySet>,
) {
    match &target_tex.passes {
        ScalePasses::Bilinear {
            bind_group,
            uniforms,
        } => {
            stage(
                belt,
                encoder,
                &uniforms.buffer,
                0,
                &uniforms.with_glow(glow),
            );
            run_fullscreen_pass(
                encoder,
                "koma scale bilinear",
                &target_tex.scaled_view,
                pipeline,
                bind_group,
                pass_timestamps(timestamps, Some(2), Some(3)),
            );
        }
        ScalePasses::Bicubic {
            intermediate_view,
            horiz_bind_group,
            horiz_uniforms,
            vert_bind_group,
            vert_uniforms,
        } => {
            // The horizontal pass draws no bars, so its glow vector stays zero.
            stage(
                belt,
                encoder,
                &horiz_uniforms.buffer,
                0,
                &horiz_uniforms.bytes,
            );
            stage(
                belt,
                encoder,
                &vert_uniforms.buffer,
                0,
                &vert_uniforms.with_glow(glow),
            );
            run_fullscreen_pass(
                encoder,
                "koma scale bicubic horiz",
                intermediate_view,
                pipeline,
                horiz_bind_group,
                pass_timestamps(timestamps, Some(2), None),
            );
            run_fullscreen_pass(
                encoder,
                "koma scale bicubic vert",
                &target_tex.scaled_view,
                pipeline,
                vert_bind_group,
                pass_timestamps(timestamps, None, Some(3)),
            );
        }
    }
}

/// A uniform buffer of `size` bytes that every draw writes through the staging belt.
pub(crate) fn uniform_buffer(device: &wgpu::Device, label: &str, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: wgpu::BufferUsages::UNIFORM.union(wgpu::BufferUsages::COPY_DST),
        mapped_at_creation: false,
    })
}

/// The 48 × 24 `Rgba16Float` ambient copy the sum pass writes and the scale pass reads (tests also copy it out).
fn ambient_copy(device: &wgpu::Device) -> wgpu::Texture {
    let usage = wgpu::TextureUsages::STORAGE_BINDING.union(wgpu::TextureUsages::TEXTURE_BINDING);
    #[cfg(test)]
    let usage = usage.union(wgpu::TextureUsages::COPY_SRC);
    create_2d(
        device,
        "koma ambient copy",
        AMBIENT_SIZE.0,
        AMBIENT_SIZE.1,
        wgpu::TextureFormat::Rgba16Float,
        usage,
    )
}

pub(crate) fn uniform_entry(
    binding: u32,
    size: usize,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size as u64),
        },
        count: None,
    }
}

pub(crate) fn texture_entry(
    binding: u32,
    sample_type: wgpu::TextureSampleType,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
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
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    fullscreen_entry_pipeline(
        device,
        label,
        bind_group_layout,
        &shader,
        "fs_main",
        target_format,
    )
}

/// A pipeline that draws one full-target triangle with `shader`'s `vs_main` and the fragment entry point `entry`.
pub(crate) fn fullscreen_entry_pipeline(
    device: &wgpu::Device,
    label: &str,
    bind_group_layout: &wgpu::BindGroupLayout,
    shader: &wgpu::ShaderModule,
    entry: &str,
    target_format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bind_group_layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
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
            entry_point: Some(entry),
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

/// Group 1 of both convert pipelines: the converted texture as a write-only storage texture and the histogram.
fn convert_target_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("koma convert target layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: compute,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: wgpu::TextureFormat::Rgba16Float,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: compute,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(crate::stats::HISTOGRAM_BYTES),
                },
                count: None,
            },
            storage_entry(2, false),
        ],
    })
}

/// The ambient sum pass and its only group: its uniforms, the partial sums, the converted picture and the ambient copy
/// it writes.
fn ambient_sum_pipeline(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::ComputePipeline) {
    let compute = wgpu::ShaderStages::COMPUTE;
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("koma ambient sum layout"),
        entries: &[
            uniform_entry(0, AMBIENT_SUM_SIZE, compute),
            storage_entry(1, true),
            texture_entry(
                2,
                wgpu::TextureSampleType::Float { filterable: false },
                compute,
            ),
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: compute,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: wgpu::TextureFormat::Rgba16Float,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
        ],
    });
    let pipeline = compute_pipeline(
        device,
        "koma ambient sum",
        [&layout],
        include_str!("shaders/ambient_sum.wgsl"),
    );
    (layout, pipeline)
}

/// A compute-stage storage buffer of `vec4<u32>` partial sums at `binding`.
fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(16),
        },
        count: None,
    }
}

/// A compute pipeline: for the convert passes group 0 holds the uniforms and the source planes and group 1 the
/// converted texture, the histogram and the ambient partial sums; the ambient sum pass has one group.
fn compute_pipeline<const GROUPS: usize>(
    device: &wgpu::Device,
    label: &str,
    layouts: [&wgpu::BindGroupLayout; GROUPS],
    wgsl: &str,
) -> wgpu::ComputePipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &layouts.map(Some),
        immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        module: &shader,
        entry_point: Some("cs_main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    })
}

/// The timestamp writes of a compute pass whose pair starts at `begin`.
fn compute_timestamps(
    query_set: Option<&wgpu::QuerySet>,
    begin: u32,
) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
    query_set.map(|query_set| wgpu::ComputePassTimestampWrites {
        query_set,
        beginning_of_pass_write_index: Some(begin),
        end_of_pass_write_index: Some(begin + 1),
    })
}

/// Writes the timestamp pair of a pass that does not run with an empty compute pass, when timing (`Some` writes).
fn skipped_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
) {
    let Some(timestamp_writes) = timestamp_writes else {
        return;
    };
    let _pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(label),
        timestamp_writes: Some(timestamp_writes),
    });
}

pub(crate) fn pass_timestamps(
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

pub(crate) fn run_fullscreen_pass(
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

    use std::time::Duration;

    use crate::colour::{self, Matrix};
    use crate::frame::Plane;
    use crate::peak::FrameStats;
    use crate::staging::Staging;
    use crate::testing::{
        OwnedFrame, OwnedSemiPlanarFrame, assert_image_near, assert_pixel_near, device,
        format_params, linear_bt709_colour, make_rgba8_target, read_rgba8, reference,
        reference_at_peak, reference_convert_pixel, reference_linear, render_linear_on, render_on,
        render_semi_planar_on, renderer, rgb_to_yuv_codes,
    };
    use crate::{SubtitleStaging, interop::cache_stand_in, layout::Rect};
    use koma_core::hw::SurfaceId;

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
        let mut renderer = renderer();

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
        // Odd in both directions and not a multiple of the 64 × 64 convert tile: 4 × 3 tiles, the last ones partial.
        let (w, h) = (199_u32, 135_u32);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let mut owned = OwnedFrame::new(PixelFormat::Yuv420p, w, h, colour, 32);
        owned.fill_plane(0, 64);
        owned.fill_plane(1, 128);
        owned.fill_plane(2, 128);
        let cyan = rgb_to_yuv_codes([0.0, 0.75, 0.75], Matrix::Bt709, false, 8);
        let yellow = rgb_to_yuv_codes([0.75, 0.75, 0.0], Matrix::Bt709, false, 8);
        for y in 0..h {
            owned.set_sample(0, w - 1, y, cyan[0]);
        }
        for x in 0..w {
            owned.set_sample(0, x, h - 1, yellow[0]);
        }
        for cy in 0..ch {
            owned.set_sample(1, cw - 1, cy, cyan[1]);
            owned.set_sample(2, cw - 1, cy, cyan[2]);
        }
        for cx in 0..cw {
            owned.set_sample(1, cx, ch - 1, yellow[1]);
            owned.set_sample(2, cx, ch - 1, yellow[2]);
        }

        let source = owned.as_source();
        let resolved = colour::resolve(&source.colour, source.format, source.width, source.height);
        let actual = render_linear_on(renderer, &source);
        for y in 0..h {
            let gpu = actual[(y * w + w - 1) as usize];
            let cpu = reference_convert_pixel(&source, &resolved, w - 1, y);
            assert_pixel_near(gpu, cpu, LINEAR_TOL, &format!("odd last col y={y}"));
        }
        for x in 0..w {
            let gpu = actual[((h - 1) * w + x) as usize];
            let cpu = reference_convert_pixel(&source, &resolved, x, h - 1);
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
            (320_u32, 180_u32, PixelFormat::Yuv420p, [0.75, 0.1, 0.1]),
            (320, 180, PixelFormat::Yuv420p, [0.2, 0.2, 0.75]),
            (176, 144, PixelFormat::Yuv420p, [0.1, 0.75, 0.1]),
            (176, 144, PixelFormat::Yuv420p10, [0.75, 0.2, 0.75]),
            (320, 180, PixelFormat::Yuv420p, [0.75, 0.75, 0.1]),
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
                .planar_y_texture()
                .expect("planar y texture exists after upload")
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
        let mut fresh = renderer();
        let target = make_rgba8_target(device, 8, 8);
        let output = Output::new(Scaler::Bilinear, Encoding::Srgb8);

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
        let mut renderer = renderer();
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
        let mut renderer = renderer();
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
                let out_cfg = Output::new(scaler, Encoding::Srgb8);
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
            let out_cfg = Output::new(scaler, Encoding::Srgb8);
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
        // 16:9 into 16:10: a 640 × 360 picture between bars of 20 rows.
        let mut hd = OwnedFrame::new(PixelFormat::Yuv420p, 480, 270, colour, 0);
        for (plane, code) in codes.into_iter().enumerate() {
            hd.fill_plane(plane, code);
        }
        let out_cfg = Output::new(Scaler::Bicubic, Encoding::Srgb8);
        let pixels = render_on(renderer, &hd.as_source(), (640, 400), out_cfg);
        for y in (0..20_usize).chain(380..400) {
            let row = &pixels[y * 640..(y + 1) * 640];
            assert!(
                row.iter().all(|&p| p == [0, 0, 0, 255]),
                "bar row {y} must be solid opaque black"
            );
        }
        for y in [20_usize, 200, 379] {
            let p = pixels[y * 640 + 320];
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
            let cfg = Output::new(scaler, Encoding::Srgb8);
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
                Output::new(Scaler::Bilinear, Encoding::Srgb8),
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
        let mut renderer = renderer();
        let colour = linear_bt709_colour(Matrix::Bt709, true);
        let white = rgb_to_yuv_codes([0.8, 0.8, 0.8], Matrix::Bt709, true, 8);
        let mut f8 = OwnedFrame::new(PixelFormat::Yuv420p, 16, 16, colour, 0);
        for (p, code) in white.into_iter().enumerate() {
            f8.fill_plane(p, code);
        }
        renderer.upload(device, queue, &f8.as_source()).unwrap();

        let target16 = make_rgba8_target(device, 16, 16);
        let bilinear = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let bicubic = Output::new(Scaler::Bicubic, Encoding::Srgb8);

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
        // Upload an intermediate size without drawing, then return to 16x16 so ConvertedTexture's
        // generation bumps while src_size stays (16, 16), forcing TargetTextures to rebind.
        let mut mid = OwnedFrame::new(PixelFormat::Yuv420p, 24, 24, colour, 0);
        mid.fill_plane(0, 128);
        renderer.upload(device, queue, &mid.as_source()).unwrap();
        renderer.upload(device, queue, &f10.as_source()).unwrap();
        draw_into(&mut renderer, device, queue, &target32, bicubic).unwrap();
        assert_ne!(renderer.scaled_texture().unwrap(), &tex_resized);
        let px = read_rgba8(device, queue, &target32)[16 * 32 + 16];
        assert!(px[1] > px[0] + 100 && px[1] > px[2] + 100, "got {px:?}");
    }

    #[cfg(not(target_os = "macos"))]
    fn read_timestamps(
        device: &wgpu::Device,
        readback: &wgpu::Buffer,
    ) -> [u64; TIMESTAMP_COUNT as usize] {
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
    fn assert_pass_stamps(scaler: Scaler, stamps: [u64; TIMESTAMP_COUNT as usize], sentinel: u64) {
        for (pass, [start, end]) in [
            ("convert", [stamps[0], stamps[1]]),
            ("scale", [stamps[2], stamps[3]]),
            ("output", [stamps[4], stamps[5]]),
            ("ambient sum", [stamps[6], stamps[7]]),
            ("glass", [stamps[8], stamps[9]]),
            ("subtitles", [stamps[10], stamps[11]]),
        ] {
            // A query that no pass wrote resolves to 0 and one never resolved keeps the sentinel.
            assert!(
                ![0, sentinel].contains(&start) && ![0, sentinel].contains(&end),
                "{scaler:?} {pass} timestamps were not written: {stamps:?}"
            );
            assert!(
                start == u64::MAX || end == u64::MAX || end >= start,
                "{scaler:?} {pass} timestamps non-monotonic: {stamps:?}"
            );
        }
    }

    fn assert_draw_timed_wiring(device: &wgpu::Device, queue: &wgpu::Queue) {
        let mut renderer = renderer();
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
        assert_compute_timestamp_wiring(device, &query_set);

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let timed_empty = renderer
            .draw_timed(
                device,
                &mut encoder,
                &target,
                Output::new(Scaler::Bilinear, Encoding::Srgb8),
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

    /// Checks the compute pass timestamp wiring and `skipped_pass` on every adapter, as above for render passes.
    fn assert_compute_timestamp_wiring(device: &wgpu::Device, occlusion: &wgpu::QuerySet) {
        assert!(compute_timestamps(None, 6).is_none());
        let wired = compute_timestamps(Some(occlusion), 6)
            .expect("Some query_set must wire compute timestamps");
        assert_eq!(wired.beginning_of_pass_write_index, Some(6));
        assert_eq!(wired.end_of_pass_write_index, Some(7));
        // wgpu validates pass timestamp writes in `begin_compute_pass`, before any backend call: an occlusion set (or a
        // device without TIMESTAMP_QUERY) makes the pass invalid and `finish` reports it, so an error shows that
        // `skipped_pass` began a pass with the writes, and no error that it recorded none.
        let pass_error = |writes| {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            skipped_pass(&mut encoder, "test skipped pass", writes);
            drop(encoder.finish());
            crate::testing::block_on(scope.pop())
        };
        assert!(
            pass_error(None).is_none(),
            "an untimed draw records no skipped pass"
        );
        assert!(
            pass_error(compute_timestamps(Some(occlusion), 8)).is_some(),
            "a timed draw begins the skipped pass with its timestamp writes"
        );
    }

    #[cfg(not(target_os = "macos"))]
    fn assert_draw_timed_gpu_queries(device: &wgpu::Device, queue: &wgpu::Queue) {
        const SENTINEL: u64 = 0x5A5A_5A5A_5A5A_5A5A;

        assert!(
            device.features().contains(wgpu::Features::TIMESTAMP_QUERY),
            "test device must support TIMESTAMP_QUERY"
        );
        let mut renderer = renderer();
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

        let glass_target = crate::textures::create_2d(
            device,
            "test timed glass",
            24,
            18,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        for scaler in [Scaler::Bilinear, Scaler::Bicubic] {
            queue.write_buffer(&resolve, 0, &sentinel_bytes);
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            // The bicubic draw switches the glow on, so the ambient sum pass runs and writes its own pair; the
            // bilinear draw renders the glass, whose passes write theirs.
            let ambient = if scaler == Scaler::Bicubic { 0.5 } else { 0.0 };
            let glass = (scaler == Scaler::Bilinear).then_some(Glass {
                target: &glass_target,
                sigma_px: 24.0,
            });
            // Only the bicubic draw has subtitles, so their pair is written once by the pass and once without it.
            let white = [255; 16];
            let image = SubtitleImage {
                pixels: &white,
                width: 2,
                height: 2,
                content: Some(crate::layout::Rect {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2,
                }),
            };
            renderer
                .set_subtitles(device, queue, (scaler == Scaler::Bicubic).then_some(&image))
                .unwrap();
            let timed = renderer
                .draw_timed(
                    device,
                    &mut encoder,
                    &target,
                    Output {
                        ambient,
                        glass,
                        ..Output::new(scaler, Encoding::Srgb8)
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
        let mut renderer = renderer();
        assert_zone_plate_scaling(&mut renderer);
        assert_letterbox_and_anamorphic(&mut renderer);
        assert_no_banding_on_ten_bit_ramp(&mut renderer);
        assert_target_pool_reuse(device, queue);
        assert_draw_timed_wiring(device, queue);
        #[cfg(not(target_os = "macos"))]
        assert_draw_timed_gpu_queries(device, queue);
    }

    fn assert_semi_planar_bars(
        renderer: &mut Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: Output,
    ) {
        for (semi_fmt, planar_fmt, matrix, full_range, transfer) in [
            (
                SemiPlanarFormat::Nv12,
                PixelFormat::Yuv420p,
                Matrix::Bt709,
                false,
                ColourTransfer::Linear,
            ),
            (
                SemiPlanarFormat::Nv12,
                PixelFormat::Yuv420p,
                Matrix::Bt709,
                true,
                ColourTransfer::Bt709,
            ),
            (
                SemiPlanarFormat::P010,
                PixelFormat::Yuv420p10,
                Matrix::Bt709,
                false,
                ColourTransfer::Srgb,
            ),
            (
                SemiPlanarFormat::P010,
                PixelFormat::Yuv420p10,
                Matrix::Bt2020,
                false,
                ColourTransfer::Linear,
            ),
        ] {
            let mut planar = make_ebu_bars(planar_fmt, matrix, full_range, 0);
            planar.colour.transfer = transfer;
            let semi = OwnedSemiPlanarFrame::from_planar_with_padding(
                semi_fmt,
                &planar,
                (planar.width, planar.height),
                (0, 0),
                [0, 0, 0],
                16,
            );
            let actual = render_semi_planar_on(
                renderer,
                &semi.as_semi_planar(),
                (planar.width, planar.height),
                output,
            );
            let expected = reference(&planar.as_source(), (planar.width, planar.height), output);
            assert_image_near(
                &actual,
                &expected,
                &format!("semi EBU {semi_fmt:?} {matrix:?} {transfer:?} full={full_range}"),
            );
        }

        let y_before = renderer.semi_planar_y_texture().unwrap().clone();
        let planar_again = make_ebu_bars(PixelFormat::Yuv420p10, Matrix::Bt709, false, 0);
        let semi_again = OwnedSemiPlanarFrame::from_planar_with_padding(
            SemiPlanarFormat::P010,
            &planar_again,
            (planar_again.width, planar_again.height),
            (0, 0),
            [0, 0, 0],
            0,
        );
        renderer
            .upload_semi_planar(device, queue, &semi_again.as_semi_planar())
            .unwrap();
        assert_eq!(
            renderer.semi_planar_y_texture().unwrap(),
            &y_before,
            "unchanged semi-planar size and format must reuse pooled textures"
        );
    }

    fn assert_semi_planar_hdr(renderer: &mut Renderer, output: Output) {
        for (transfer, hdr) in [
            (
                ColourTransfer::Pq,
                HdrMetadata {
                    content_light: Some(ContentLight {
                        max_cll: 1000,
                        max_fall: 400,
                    }),
                    mastering: None,
                },
            ),
            (ColourTransfer::Hlg, HdrMetadata::default()),
        ] {
            let width = 64_u32;
            let height = 8_u32;
            let colour = ColourDescription {
                matrix: ColourMatrix::Bt2020Ncl,
                range: ColourRange::Limited,
                primaries: ColourPrimaries::Bt2020,
                transfer,
                chroma: ChromaLocation::Left,
            };
            let mut planar = OwnedFrame::new(PixelFormat::Yuv420p10, width, height, colour, 0);
            planar.hdr = hdr;
            for x in 0..width {
                let t = f64::from(x) / f64::from(width - 1);
                let codes = rgb_to_yuv_codes([t, t * 0.85, t * 0.6], Matrix::Bt2020, false, 10);
                for y in 0..height {
                    planar.set_sample(0, x, y, codes[0]);
                }
                if x % 2 == 0 {
                    for cy in 0..height / 2 {
                        planar.set_sample(1, x / 2, cy, codes[1]);
                        planar.set_sample(2, x / 2, cy, codes[2]);
                    }
                }
            }
            let semi = OwnedSemiPlanarFrame::from_planar_with_padding(
                SemiPlanarFormat::P010,
                &planar,
                (width, height),
                (0, 0),
                [0, 0, 0],
                0,
            );
            let actual =
                render_semi_planar_on(renderer, &semi.as_semi_planar(), (width, height), output);
            let expected = reference(&planar.as_source(), (width, height), output);
            assert_image_near(&actual, &expected, &format!("semi {transfer:?} ramp"));
        }
    }

    fn assert_semi_planar_siting_and_padding(renderer: &mut Renderer, output: Output) {
        for (semi_fmt, planar_fmt, bits) in [
            (SemiPlanarFormat::Nv12, PixelFormat::Yuv420p, 8_u32),
            (SemiPlanarFormat::P010, PixelFormat::Yuv420p10, 10_u32),
        ] {
            for siting in [ChromaLocation::Left, ChromaLocation::Centre] {
                let mut colour = linear_bt709_colour(Matrix::Bt709, true);
                colour.chroma = siting;
                let mut planar = OwnedFrame::new(planar_fmt, 16, 16, colour, 0);
                let mid = 1_u16 << (bits - 1);
                let hi = (1_u16 << bits) - 1;
                planar.fill_plane(0, mid);
                planar.fill_plane(1, mid);
                planar.fill_plane(2, mid);
                planar.set_sample(1, 3, 3, hi);
                planar.set_sample(2, 5, 4, hi);
                let semi = OwnedSemiPlanarFrame::from_planar_with_padding(
                    semi_fmt,
                    &planar,
                    (16, 16),
                    (0, 0),
                    [0, 0, 0],
                    0,
                );
                let actual =
                    render_semi_planar_on(renderer, &semi.as_semi_planar(), (16, 16), output);
                let expected = reference(&planar.as_source(), (16, 16), output);
                assert_image_near(
                    &actual,
                    &expected,
                    &format!("semi siting {semi_fmt:?} {siting:?}"),
                );
            }
        }

        // 192x120 visible crop inside 192x128 coded P010 with toxic bright magenta in rows 120..128 (chroma rows
        // 60..64), as 1080p surfaces are coded 1088 rows high.
        for siting in [ChromaLocation::Left, ChromaLocation::TopLeft] {
            let mut colour = linear_bt709_colour(Matrix::Bt709, false);
            colour.chroma = siting;
            let mut planar = OwnedFrame::new(PixelFormat::Yuv420p10, 192, 120, colour, 0);
            let green = rgb_to_yuv_codes([0.1, 0.7, 0.1], Matrix::Bt709, false, 10);
            for (p, code) in green.into_iter().enumerate() {
                planar.fill_plane(p, code);
            }
            let semi = OwnedSemiPlanarFrame::from_planar_with_padding(
                SemiPlanarFormat::P010,
                &planar,
                (192, 128),
                (0, 0),
                [1023, 1023, 1023],
                0,
            );
            let actual =
                render_semi_planar_on(renderer, &semi.as_semi_planar(), (192, 120), output);
            let expected = reference(&planar.as_source(), (192, 120), output);
            assert_image_near(
                &actual,
                &expected,
                &format!("192x120 in 192x128 toxic padding ({siting:?})"),
            );
        }

        // Offset crop (16, 12, 320, 180) inside 384x256 coded P010 & NV12 surrounded by toxic magenta.
        for (semi_fmt, planar_fmt, toxic) in [
            (
                SemiPlanarFormat::P010,
                PixelFormat::Yuv420p10,
                [1023, 1023, 1023],
            ),
            (
                SemiPlanarFormat::Nv12,
                PixelFormat::Yuv420p,
                [255, 255, 255],
            ),
        ] {
            let mut colour = linear_bt709_colour(Matrix::Bt709, false);
            colour.chroma = ChromaLocation::Centre;
            let mut planar = OwnedFrame::new(planar_fmt, 320, 180, colour, 0);
            let (bits, _) = format_params(planar_fmt);
            let teal = rgb_to_yuv_codes([0.05, 0.55, 0.65], Matrix::Bt709, false, bits);
            for (p, code) in teal.into_iter().enumerate() {
                planar.fill_plane(p, code);
            }
            let semi = OwnedSemiPlanarFrame::from_planar_with_padding(
                semi_fmt,
                &planar,
                (384, 256),
                (16, 12),
                toxic,
                0,
            );
            let actual =
                render_semi_planar_on(renderer, &semi.as_semi_planar(), (320, 180), output);
            let expected = reference(&planar.as_source(), (320, 180), output);
            assert_image_near(
                &actual,
                &expected,
                &format!("offset crop 16,12 320x180 in 384x256 ({semi_fmt:?})"),
            );
        }
    }

    #[test]
    fn semi_planar_nv12_and_p010_and_coded_padding_match_cpu_reference() {
        let (device, queue) = device();
        let mut renderer = renderer();
        let output = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        assert_semi_planar_bars(&mut renderer, device, queue, output);
        assert_semi_planar_hdr(&mut renderer, output);
        assert_semi_planar_siting_and_padding(&mut renderer, output);

        let colour = linear_bt709_colour(Matrix::Bt709, true);
        let mut tiny_planar = OwnedFrame::new(PixelFormat::Yuv420p, 1, 1, colour, 0);
        let orange = rgb_to_yuv_codes([0.8, 0.4, 0.1], Matrix::Bt709, true, 8);
        for (p, code) in orange.into_iter().enumerate() {
            tiny_planar.fill_plane(p, code);
        }
        let mut tiny_semi = OwnedSemiPlanarFrame::from_planar_with_padding(
            SemiPlanarFormat::Nv12,
            &tiny_planar,
            (1, 1),
            (0, 0),
            [0, 0, 0],
            0,
        );
        // Single-row frames permit arbitrarily large strides (`usize::MAX`) without overflowing `u32`.
        tiny_semi.y_stride = usize::MAX;
        tiny_semi.uv_stride = usize::MAX;
        let tiny_actual =
            render_semi_planar_on(&mut renderer, &tiny_semi.as_semi_planar(), (1, 1), output);
        let tiny_expected = reference(&tiny_planar.as_source(), (1, 1), output);
        assert_image_near(&tiny_actual, &tiny_expected, "semi 1x1");

        let bad = SemiPlanarFrame {
            format: SemiPlanarFormat::Nv12,
            coded_width: 16,
            coded_height: 16,
            crop: CropRect::full(0, 16),
            y_plane: Plane {
                data: &[],
                stride: 0,
            },
            uv_plane: Plane {
                data: &[],
                stride: 0,
            },
            sample_aspect: (1, 1),
            colour: ColourDescription::default(),
            hdr: HdrMetadata::default(),
        };
        assert_eq!(
            renderer.upload_semi_planar(device, queue, &bad),
            Err(RenderError::PlaneMismatch { plane: 0 })
        );
        let target = make_rgba8_target(device, 4, 4);
        draw_into(&mut renderer, device, queue, &target, output).unwrap();
        let black = read_rgba8(device, queue, &target);
        assert!(black.iter().all(|&p| p == [0, 0, 0, 255]));
    }

    /// A 64 × 8 HDR10 PQ grey ramp up to 10 000 cd/m² stating `MaxCLL` 1000 cd/m², so its highlights pass the knee.
    fn make_pq_ramp() -> OwnedFrame {
        let colour = ColourDescription {
            matrix: ColourMatrix::Bt2020Ncl,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt2020,
            transfer: ColourTransfer::Pq,
            chroma: ChromaLocation::Left,
        };
        let mut frame = OwnedFrame::new(PixelFormat::Yuv420p10, 64, 8, colour, 0);
        frame.hdr = HdrMetadata {
            content_light: Some(ContentLight {
                max_cll: 1000,
                max_fall: 400,
            }),
            mastering: None,
        };
        for x in 0..64 {
            let t = f64::from(x) / 63.0;
            let codes = rgb_to_yuv_codes([t, t, t], Matrix::Bt2020, false, 10);
            for y in 0..8 {
                frame.set_sample(0, x, y, codes[0]);
            }
            for cy in 0..4 {
                frame.set_sample(1, x / 2, cy, codes[1]);
                frame.set_sample(2, x / 2, cy, codes[2]);
            }
        }
        frame
    }

    /// Statistics of a scene whose highlights reach 300 cd/m².
    const PEAK_300: FrameStats = FrameStats {
        peak_nits: 300.0,
        mean_pq: 0.5,
    };

    fn draw_and_read(
        renderer: &mut Renderer,
        target: &wgpu::Texture,
        output: Output<'_>,
    ) -> Vec<[u8; 4]> {
        let (device, queue) = device();
        draw_into(renderer, device, queue, target, output).unwrap();
        read_rgba8(device, queue, target)
    }

    /// Subtitles that cover the whole of a 64 x 8 picture in white.
    fn white_subtitles(pixels: &[u8]) -> SubtitleImage<'_> {
        SubtitleImage {
            pixels,
            width: 64,
            height: 8,
            content: Some(Rect {
                x: 0,
                y: 0,
                width: 64,
                height: 8,
            }),
        }
    }

    #[test]
    fn forgetting_a_film_draws_black_and_empties_the_cache() {
        let (device, queue) = device();
        let mut renderer = renderer();
        let frame = make_pq_ramp();
        let output = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let target = make_rgba8_target(device, 64, 8);
        renderer.upload(device, queue, &frame.as_source()).unwrap();
        let pixels = vec![255; 64 * 8 * 4];
        let subtitles = white_subtitles(&pixels);
        renderer
            .set_subtitles(device, queue, Some(&subtitles))
            .unwrap();
        // Some that still wait for their copy, too.
        let slot = SubtitleStaging::new(device.clone())
            .write(&subtitles)
            .unwrap();
        renderer.set_subtitles_staged(device, slot);
        let surface = SurfaceId {
            pool_id: 7,
            handle: 1,
        };
        cache_stand_in(&mut renderer.gpu_cache, device, surface);

        renderer.forget_film();

        assert!(renderer.gpu_cache.get(surface).is_none());
        assert_eq!(
            (renderer.gpu_cache.len(), renderer.gpu_cache.active_pool()),
            (0, None)
        );
        assert!(!renderer.has_subtitles() && !renderer.subtitles.has_pending());
        let black = draw_and_read(&mut renderer, &target, output);
        assert!(black.iter().all(|&pixel| pixel == [0, 0, 0, 255]));
    }

    #[test]
    fn a_film_after_forgetting_draws_as_before() {
        let (device, queue) = device();
        let mut renderer = renderer();
        let frame = make_pq_ramp();
        let source = frame.as_source();
        let size = (64, 8);
        // The static peak: the tracked one of the draw before is reset by a film's first picture, not by forgetting.
        let output = Output {
            dynamic_peak: false,
            ..Output::new(Scaler::Bilinear, Encoding::Srgb8)
        };
        let target = make_rgba8_target(device, size.0, size.1);
        let pixels = vec![255; 64 * 8 * 4];
        renderer.upload(device, queue, &source).unwrap();
        renderer
            .set_subtitles(device, queue, Some(&white_subtitles(&pixels)))
            .unwrap();
        draw_and_read(&mut renderer, &target, output);

        renderer.forget_film();
        renderer.upload(device, queue, &source).unwrap();

        // The picture again, and nothing of the subtitles of the film before.
        assert_image_near(
            &draw_and_read(&mut renderer, &target, output),
            &reference(&source, size, output),
            "after forgetting",
        );
    }

    #[test]
    fn output_new_defaults() {
        assert_eq!(
            Output::new(Scaler::Bicubic, Encoding::Srgb8),
            Output {
                scaler: Scaler::Bicubic,
                encoding: Encoding::Srgb8,
                ambient: 0.0,
                glass: None,
                dynamic_peak: true,
                frame: FrameTiming::REPEAT,
            }
        );
        assert_eq!(
            FrameTiming::REPEAT,
            FrameTiming {
                new: false,
                discontinuity: false,
                elapsed: Duration::ZERO,
            }
        );
    }

    #[test]
    fn only_pq_follows_the_draw_peak() {
        let tone = |transfer| Tone {
            transfer,
            static_peak: 4000.0,
        };
        assert_eq!(tone(Transfer::Pq).curve(300.0), Some(Curve::new(300.0)));
        assert_eq!(tone(Transfer::Hlg).curve(300.0), Some(Curve::new(1000.0)));
        for transfer in [Transfer::Bt1886, Transfer::Srgb, Transfer::Linear] {
            assert_eq!(tone(transfer).curve(300.0), None);
        }
    }

    #[test]
    fn paused_frame_redraws_with_new_uniforms() {
        let (device, queue) = device();
        let mut renderer = renderer();
        let frame = make_pq_ramp();
        let source = frame.as_source();
        let size = (64, 8);
        let dynamic = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let fixed = Output {
            dynamic_peak: false,
            ..dynamic
        };
        renderer.upload(device, queue, &source).unwrap();
        let target = make_rgba8_target(device, size.0, size.1);

        let unfed = draw_and_read(&mut renderer, &target, dynamic);
        assert_image_near(
            &unfed,
            &reference(&source, size, dynamic),
            "before statistics",
        );
        renderer.feed_stats_for_test(PEAK_300, Duration::from_millis(42));
        let dynamic_300 = draw_and_read(&mut renderer, &target, dynamic);
        assert_image_near(
            &dynamic_300,
            &reference_at_peak(&source, size, dynamic, 300.0),
            "dynamic peak 300",
        );
        let fixed_1000 = draw_and_read(&mut renderer, &target, fixed);
        assert_image_near(&fixed_1000, &reference(&source, size, fixed), "static peak");
        // The highlights below the 1000 cd/m² clip are brighter under the lower peak.
        for x in 38..46 {
            assert!(dynamic_300[x][0] > fixed_1000[x][0], "highlight at {x}");
        }
    }

    #[test]
    fn staged_frame_curve_is_corrected_at_draw() {
        let (device, queue) = device();
        let mut renderer = renderer();
        let frame = make_pq_ramp();
        let source = frame.as_source();
        let size = (64, 8);
        let dynamic = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let staging = Staging::new(device, PixelFormat::Yuv420p10, size.0, size.1, 1).unwrap();
        let target = make_rgba8_target(device, size.0, size.1);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.upload_staged(device, queue, &mut encoder, staging.write(&source).unwrap());
        renderer.feed_stats_for_test(PEAK_300, Duration::from_millis(42));
        renderer
            .draw(device, &mut encoder, &target, dynamic)
            .unwrap();
        queue.submit([encoder.finish()]);
        assert_image_near(
            &read_rgba8(device, queue, &target),
            &reference_at_peak(&source, size, dynamic, 300.0),
            "staged dynamic peak",
        );
        let fixed = Output {
            dynamic_peak: false,
            ..dynamic
        };
        let fixed_1000 = draw_and_read(&mut renderer, &target, fixed);
        assert_image_near(
            &fixed_1000,
            &reference(&source, size, fixed),
            "staged static peak",
        );
    }
}
