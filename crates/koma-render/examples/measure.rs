//! Measures 4K 10-bit 4:2:0 upload wall time and per-pass GPU timestamps over 600 frames (step 5a, Task 12).
//!
//! The direct-upload runs draw a PQ frame with the histogram counted on every frame, the same frame with nothing
//! counted (dynamic peak off), an SDR frame, the SDR frame with ambient glow, a PQ frame with ambient glow and glass
//! shown, and semi-planar NV12 SDR and P010 SDR/PQ frames with and without ambient glow, and report every timestamp
//! pair plus convert + scale (step 5c, V-89).
//!
//! The `sub` case draws the PQ frame with nothing counted under a two-line subtitle cue, and also reports the UI-thread
//! time of uploading that cue's box and a full 3840 x 2160 canvas (step 6d), directly and staged. "ui" is the time to
//! set, draw and submit; "fill" is the copy that the subtitle thread makes, taken here on the same thread in turn. Run it with `measure sub`.
//!
//! The `art` case uploads pictures as the frames of the artwork service do, 60 a second: the UI-thread time of recording
//! the copies, retiring the textures of earlier frames and submitting, alone and with 4K texture copies submitted in the
//! same time (also timed apart), while two threads keep creating staged pictures; and the time to stage one picture beside
//! them. The GPU is waited for only when three frames are open, so that a submit also frees what earlier frames are done
//! with. Slint's work for new textures is not
//! in it. Run it with `measure art`.
//!
//! Run on the integrated GPU with `DRI_PRIME=0 cargo run --release -p koma-render --example measure`
//! and on the discrete GPU with `DRI_PRIME=1 cargo run --release -p koma-render --example measure`.

// A developer benchmark reports on the terminal.
#![allow(clippy::print_stdout)]

use std::collections::VecDeque;
use std::error::Error;
use std::future::Future;
use std::mem;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use koma_core::hw::{CropRect, SemiPlanarFormat};
use koma_core::{
    ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries, ColourRange, ColourTransfer,
    ContentLight, HdrMetadata, PixelFormat,
};
use koma_render::frame::{Plane, SemiPlanarFrame, SourceFrame};
use koma_render::layout::Rect;
use koma_render::{
    Encoding, FrameTiming, Glass, Output, Renderer, Scaler, StagedPicture, Staging, SubtitleImage,
    SubtitleStaging, TIMESTAMP_COUNT, glass_size,
};

const SRC_W: u32 = 3840;
const SRC_H: u32 = 2160;
const TARGET_W: u32 = 2560;
const TARGET_H: u32 = 1600;
const WARMUP: usize = 30;
const FRAMES: usize = 600;
/// Timestamp pairs written per draw, one for each of six passes: convert, scale, output, ambient sum, glass, subtitles.
const PASSES: usize = TIMESTAMP_COUNT as usize / 2;
const PASS_NAMES: [&str; 6] = [
    "convert",
    "scale",
    "output",
    "ambient sum",
    "glass",
    "subtitles",
];

/// The Balanced ambient glow level (`ambient-balanced` theme token, 0.5) used by the glow case. It mirrors
/// `koma-viewer`'s Balanced level, a theme-token value copied under the owner's exception of 2026-12-19 (step 5
/// design §7.7) until `koma-ui`'s theme exists.
const GLOW_LEVEL: f32 = 0.5;

/// The `glass` backdrop blur (24 px) in physical pixels at scale factor 1, used by the glass case. It mirrors
/// `koma-viewer`'s 24-pixel blur, a theme-token value copied under the owner's exception of 2026-12-19 (step 5 design
/// §7.7) until `koma-ui`'s theme exists.
const GLASS_SIGMA_PX: f32 = 24.0;

/// The `sub` case's canvas, as large as the target.
const SUB_CANVAS: (u32, u32) = (TARGET_W, TARGET_H);
/// A full-width box as high as two lines of medium text, near the bottom of [`SUB_CANVAS`].
const SUB_CUE: Rect = Rect {
    x: 0,
    y: 1440,
    width: TARGET_W,
    height: 120,
};
/// The canvas whose whole area is uploaded for the worst-case `set_subtitles` time.
const FULL_CANVAS: (u32, u32) = (3840, 2160);
/// Timed `set_subtitles` calls per box.
const UPLOADS: usize = 100;

/// The most one frame of the artwork service copies, as `koma_artwork::FRAME_BYTES` and `FRAME_PICTURES`, which this
/// crate does not depend on.
const ART_FRAME_BYTES: u32 = 4 * 1024 * 1024;
const ART_FRAME_PICTURES: u32 = 16;
/// Timed frames of the `art` case per shape and GPU load: 600 with the [`WARMUP`] ones.
const ART_FRAMES: usize = 570;
/// The GPU is waited for when this many frames are open.
const ART_OPEN_FRAMES: usize = 3;
/// The time between two frames at 60 Hz.
const ART_FRAME: Duration = Duration::from_micros(16_667);
/// 4K texture copies submitted before each timed frame of the loaded runs.
const ART_COPIES: usize = 8;
/// How long a worker takes to decode a picture, between two that it stages.
const ART_DECODE: Duration = Duration::from_millis(15);

/// What a direct-upload run draws.
#[derive(Clone, Copy, Debug)]
enum Case {
    /// The PQ frame, every draw a new frame with dynamic peak on, so the convert pass counts the histogram.
    PqCounting,
    /// The PQ frame with dynamic peak off, so nothing is counted.
    PqNotCounting,
    /// The same picture tagged BT.709 SDR, which counts nothing.
    Sdr,
    /// The PQ frame with dynamic peak on, ambient glow at Balanced and glass shown.
    PqGlowGlass,
    /// The planar SDR frame with ambient glow at Balanced and no glass.
    SdrGlow,
    /// An 8-bit NV12 frame with the SDR colour description, no ambient glow and no glass.
    SemiSdr,
    /// The same NV12 frame with ambient glow at Balanced and no glass.
    SemiSdrGlow,
    /// A P010 frame with the PQ colour description, dynamic peak off, no ambient glow and no glass.
    SemiPq,
    /// The same P010 PQ frame with ambient glow at Balanced and no glass.
    SemiPqGlow,
    /// A P010 frame with the SDR colour description, no ambient glow and no glass.
    Semi10Sdr,
    /// The same P010 SDR frame with ambient glow at Balanced and no glass.
    Semi10SdrGlow,
    /// The PQ frame with dynamic peak off under a two-line subtitle cue.
    PqSubtitles,
}

impl Case {
    const ALL: [Case; 12] = [
        Case::PqCounting,
        Case::PqNotCounting,
        Case::Sdr,
        Case::PqGlowGlass,
        Case::SdrGlow,
        Case::SemiSdr,
        Case::SemiSdrGlow,
        Case::SemiPq,
        Case::SemiPqGlow,
        Case::Semi10Sdr,
        Case::Semi10SdrGlow,
        Case::PqSubtitles,
    ];

    fn name(self) -> &'static str {
        match self {
            Case::PqCounting => "pq-counting",
            Case::PqNotCounting => "pq",
            Case::Sdr => "sdr",
            Case::PqGlowGlass => "pq-glow-glass",
            Case::SdrGlow => "sdr-glow",
            Case::SemiSdr => "semi-sdr",
            Case::SemiSdrGlow => "semi-sdr-glow",
            Case::SemiPq => "semi-pq",
            Case::SemiPqGlow => "semi-pq-glow",
            Case::Semi10Sdr => "semi10-sdr",
            Case::Semi10SdrGlow => "semi10-sdr-glow",
            Case::PqSubtitles => "sub",
        }
    }

    fn parse(arg: &str) -> Result<Case, Box<dyn Error>> {
        Case::ALL
            .into_iter()
            .find(|case| case.name() == arg)
            .ok_or_else(|| format!("unknown case {arg}").into())
    }

    fn output(self, scaler: Scaler, glass: &wgpu::Texture) -> Output<'_> {
        let glow = matches!(
            self,
            Case::PqGlowGlass
                | Case::SdrGlow
                | Case::SemiSdrGlow
                | Case::SemiPqGlow
                | Case::Semi10SdrGlow
        );
        Output {
            ambient: if glow { GLOW_LEVEL } else { 0.0 },
            glass: matches!(self, Case::PqGlowGlass).then_some(Glass {
                target: glass,
                sigma_px: GLASS_SIGMA_PX,
            }),
            dynamic_peak: matches!(self, Case::PqCounting | Case::PqGlowGlass),
            frame: FrameTiming {
                new: true,
                discontinuity: false,
                elapsed: Duration::from_micros(41_708),
            },
            ..Output::new(scaler, Encoding::Srgb8)
        }
    }
}

struct ThreadWaker(Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => thread::park(),
        }
    }
}

fn percentile(samples: &mut [f64], p: f64) -> f64 {
    samples.sort_by(f64::total_cmp);
    // sample counts (at most 600) and p in [0.0, 1.0] fit exactly in f64 and usize
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let idx = (((samples.len() - 1) as f64) * p).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

fn make_4k_hdr10_planes() -> ([Vec<u8>; 3], [usize; 3]) {
    let y_stride = (SRC_W as usize) * 2;
    let c_stride = ((SRC_W / 2) as usize) * 2;
    let mut y = vec![0_u8; y_stride * SRC_H as usize];
    let mut cb = vec![0_u8; c_stride * (SRC_H / 2) as usize];
    let mut cr = vec![0_u8; c_stride * (SRC_H / 2) as usize];
    for (row, chunk) in y.chunks_exact_mut(y_stride).enumerate() {
        let code = u16::try_from(64 + (row * 876) / SRC_H as usize)
            .unwrap_or(940)
            .to_le_bytes();
        for px in chunk.chunks_exact_mut(2) {
            px.copy_from_slice(&code);
        }
    }
    let mid = 512_u16.to_le_bytes();
    for buf in [&mut cb, &mut cr] {
        for px in buf.chunks_exact_mut(2) {
            px.copy_from_slice(&mid);
        }
    }
    ([y, cb, cr], [y_stride, c_stride, c_stride])
}

/// Builds the 4K semi-planar luma ramp and mid-chroma buffers for `format`, using the same 10-bit codes as
/// [`make_4k_hdr10_planes`] (NV12 stores them shifted right by 2; P010 stores them in the upper bits of 16-bit
/// components).
fn make_4k_semi_planar_planes(format: SemiPlanarFormat) -> ([Vec<u8>; 2], [usize; 2]) {
    let bpc = format.bytes_per_component();
    let (chroma_w, chroma_h) = SemiPlanarFormat::chroma_dimensions(SRC_W, SRC_H);
    let y_stride = (SRC_W as usize) * bpc;
    let uv_stride = (chroma_w as usize) * (2 * bpc);
    let mut y = vec![0_u8; y_stride * SRC_H as usize];
    let mut uv = vec![0_u8; uv_stride * chroma_h as usize];
    match format {
        SemiPlanarFormat::Nv12 => {
            for (row, chunk) in y.chunks_exact_mut(y_stride).enumerate() {
                let code = u8::try_from((64 + (row * 876) / SRC_H as usize) >> 2).unwrap_or(255);
                chunk.fill(code);
            }
            uv.fill(128);
        }
        SemiPlanarFormat::P010 => {
            for (row, chunk) in y.chunks_exact_mut(y_stride).enumerate() {
                let code = u16::try_from(64 + (row * 876) / SRC_H as usize).unwrap_or(940) << 6;
                let bytes = code.to_le_bytes();
                for px in chunk.chunks_exact_mut(2) {
                    px.copy_from_slice(&bytes);
                }
            }
            let mid = (512_u16 << 6).to_le_bytes();
            for px in uv.chunks_exact_mut(2) {
                px.copy_from_slice(&mid);
            }
        }
    }
    ([y, uv], [y_stride, uv_stride])
}

/// A direct-upload source: a planar software frame or a semi-planar hardware-layout frame.
#[derive(Clone, Copy)]
enum Source<'a> {
    /// Borrowed planar YUV frame uploaded with [`Renderer::upload`].
    Planar(&'a SourceFrame<'a>),
    /// Borrowed semi-planar NV12/P010 frame uploaded with [`Renderer::upload_semi_planar`].
    Semi(&'a SemiPlanarFrame<'a>),
}

impl Source<'_> {
    /// Uploads the frame to `renderer` for the next draw.
    fn upload(
        self,
        renderer: &mut Renderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<(), Box<dyn Error>> {
        match self {
            Source::Planar(frame) => renderer.upload(device, queue, frame)?,
            Source::Semi(frame) => renderer.upload_semi_planar(device, queue, frame)?,
        }
        Ok(())
    }

    /// The source layout name printed in the per-case header.
    fn format_name(self) -> &'static str {
        match self {
            Source::Planar(_) => "Yuv420p10",
            Source::Semi(frame) => match frame.format {
                SemiPlanarFormat::Nv12 => "NV12",
                SemiPlanarFormat::P010 => "P010",
            },
        }
    }
}

struct Timestamps {
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    resolve_size: u64,
    period_ms: f64,
}

impl Timestamps {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, label: &str) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let resolve_size = u64::from(TIMESTAMP_COUNT) * 8;
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some(label),
            ty: wgpu::QueryType::Timestamp,
            count: TIMESTAMP_COUNT,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("measure resolve"),
            size: resolve_size,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("measure readback"),
            size: resolve_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let period_ms = f64::from(queue.get_timestamp_period()) / 1_000_000.0;
        Some(Self {
            query_set,
            resolve,
            readback,
            resolve_size,
            period_ms,
        })
    }

    fn draw_and_resolve(
        &self,
        device: &wgpu::Device,
        renderer: &mut Renderer,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        output: Output,
    ) -> Result<bool, Box<dyn Error>> {
        let timed = renderer.draw_timed(device, encoder, target, output, &self.query_set)?;
        if timed {
            encoder.resolve_query_set(&self.query_set, 0..TIMESTAMP_COUNT, &self.resolve, 0);
            encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, self.resolve_size);
        }
        Ok(timed)
    }

    fn read_passes(&self, device: &wgpu::Device) -> Result<[f64; PASSES], Box<dyn Error>> {
        let slice = self.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device.poll(wgpu::PollType::wait_indefinitely())?;
        rx.recv()??;
        let raw = slice.get_mapped_range()?;
        let s: [u64; TIMESTAMP_COUNT as usize] = std::array::from_fn(|i| {
            let mut bytes = [0_u8; 8];
            bytes.copy_from_slice(&raw[i * 8..i * 8 + 8]);
            u64::from_le_bytes(bytes)
        });
        drop(raw);
        self.readback.unmap();
        // per-pass tick deltas are well within f64 exact integer range
        #[allow(clippy::cast_precision_loss)]
        let ms = |a: u64, b: u64| {
            if a == u64::MAX || b == u64::MAX {
                0.0
            } else {
                b.saturating_sub(a) as f64 * self.period_ms
            }
        };
        Ok(std::array::from_fn(|i| ms(s[2 * i], s[2 * i + 1])))
    }
}

fn print_summary(label: &str, samples: &mut [f64], show_max: bool) {
    let p50 = percentile(samples, 0.50);
    let p99 = percentile(samples, 0.99);
    if show_max {
        let max = percentile(samples, 1.00);
        println!("  {label:<24} p50 = {p50:.3} ms, p99 = {p99:.3} ms, max = {max:.3} ms");
    } else {
        println!("  {label:<24} p50 = {p50:.3} ms, p99 = {p99:.3} ms");
    }
}

/// Premultiplied sRGB RGBA8 pixels of a canvas of `size`, clear outside `content` and filled inside it with an
/// 8 x 8 glyph-like tile: from the edge of the tile inwards clear, 85 % black, a half-transparent white edge and opaque
/// white. `shift` moves the tile sideways, so that two canvases differ.
fn subtitle_pixels(size: (u32, u32), content: Rect, shift: u32) -> Vec<u8> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let mut pixels = vec![0_u8; width * height * 4];
    let rows = pixels
        .chunks_exact_mut(width * 4)
        .zip(0_u32..)
        .skip(content.y as usize)
        .take(content.height as usize);
    for (row, y) in rows {
        let columns = row
            .chunks_exact_mut(4)
            .zip(0_u32..)
            .skip(content.x as usize)
            .take(content.width as usize);
        for (pixel, x) in columns {
            let (u, v) = ((x + shift) % 8, y % 8);
            let ring = u.min(7 - u).min(v).min(7 - v);
            pixel.copy_from_slice(&match ring {
                0 => [0, 0, 0, 0],
                1 => [0, 0, 0, 217],
                2 => [128, 128, 128, 128],
                _ => [255, 255, 255, 255],
            });
        }
    }
    pixels
}

/// Prints the UI-thread time of one `set_subtitles` of `content`, alternating between two canvases. The submit that
/// sends the upload and the wait for the GPU are not timed.
fn measure_subtitle_upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    size: (u32, u32),
    content: Rect,
) -> Result<(), Box<dyn Error>> {
    let canvases = [0, 4].map(|shift| subtitle_pixels(size, content, shift));
    let mut renderer = Renderer::new(device);
    let mut samples = Vec::with_capacity(UPLOADS);
    // The first call creates the texture, so it is not timed; the timed calls start with the other canvas.
    for (step, pixels) in canvases.iter().cycle().take(UPLOADS + 1).enumerate() {
        let image = SubtitleImage {
            pixels,
            width: size.0,
            height: size.1,
            content: Some(content),
        };
        let t0 = Instant::now();
        renderer.set_subtitles(device, queue, Some(&image))?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        queue.submit([]);
        device.poll(wgpu::PollType::wait_indefinitely())?;
        if step > 0 {
            samples.push(ms);
        }
    }
    print_summary(label, &mut samples, true);
    Ok(())
}

/// Prints the UI-thread time to set a changed `content` box, draw and submit, directly and staged, and the time to fill
/// the staging buffer. `renderer` has a frame; the waits for the GPU are not timed.
fn measure_subtitle_draw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut Renderer,
    (target, output): (&wgpu::Texture, Output<'_>),
    label: &str,
    size: (u32, u32),
    content: Rect,
) -> Result<(), Box<dyn Error>> {
    let canvases = [0, 4].map(|shift| subtitle_pixels(size, content, shift));
    let mut staging = SubtitleStaging::new(device.clone());
    for staged in [false, true] {
        let mut fill_ms = Vec::with_capacity(UPLOADS);
        let mut ui_ms = Vec::with_capacity(UPLOADS);
        // The first round creates the texture and the ring, so it is not counted.
        for (step, pixels) in canvases.iter().cycle().take(UPLOADS + 1).enumerate() {
            let image = SubtitleImage {
                pixels,
                width: size.0,
                height: size.1,
                content: Some(content),
            };
            let t0 = Instant::now();
            let slot = staged.then(|| staging.write(&image)).transpose()?;
            let fill = t0.elapsed().as_secs_f64() * 1000.0;

            let t0 = Instant::now();
            match slot {
                Some(slot) => renderer.set_subtitles_staged(device, slot),
                None => renderer.set_subtitles(device, queue, Some(&image))?,
            }
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            renderer.draw(device, &mut encoder, target, output)?;
            queue.submit([encoder.finish()]);
            let ui = t0.elapsed().as_secs_f64() * 1000.0;
            device.poll(wgpu::PollType::wait_indefinitely())?;
            if step > 0 {
                fill_ms.push(fill);
                ui_ms.push(ui);
            }
        }
        if staged {
            print_summary(&format!("{label} staged ui:"), &mut ui_ms, true);
            print_summary(&format!("{label} staged fill:"), &mut fill_ms, true);
        } else {
            print_summary(&format!("{label} direct ui:"), &mut ui_ms, true);
        }
    }
    Ok(())
}

fn measure_scaler(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut Renderer,
    targets: (&wgpu::Texture, &wgpu::Texture),
    source: Source<'_>,
    scaler: Scaler,
    case: Case,
) -> Result<(), Box<dyn Error>> {
    let (target, glass) = targets;
    let output = case.output(scaler, glass);
    let subtitles =
        matches!(case, Case::PqSubtitles).then(|| subtitle_pixels(SUB_CANVAS, SUB_CUE, 0));
    let image = subtitles.as_deref().map(|pixels| SubtitleImage {
        pixels,
        width: SUB_CANVAS.0,
        height: SUB_CANVAS.1,
        content: Some(SUB_CUE),
    });
    renderer.set_subtitles(device, queue, image.as_ref())?;
    let timestamps = Timestamps::new(device, queue, "measure timestamps");
    let mut upload_ms = Vec::with_capacity(FRAMES);
    let mut ui_ms = Vec::with_capacity(FRAMES);
    let mut pass_ms: [Vec<f64>; PASSES] = std::array::from_fn(|_| Vec::with_capacity(FRAMES));
    let mut convert_scale_ms = Vec::with_capacity(FRAMES);
    let mut gpu_total_ms = Vec::with_capacity(FRAMES);
    let mut counted = 0_usize;

    for step in 0..(WARMUP + FRAMES) {
        let t0 = Instant::now();
        source.upload(renderer, device, queue)?;
        let up = t0.elapsed().as_secs_f64() * 1000.0;

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let timed = if let Some(ts) = &timestamps {
            ts.draw_and_resolve(device, renderer, &mut encoder, target, output)?
        } else {
            renderer.draw(device, &mut encoder, target, output)?;
            false
        };
        // `wants_redraw()` is true only while a histogram readback is pending, and every earlier readback has landed
        // (the previous frame was waited for), so here it means "this draw counted".
        let counting = renderer.wants_redraw();
        queue.submit([encoder.finish()]);
        let ui = t0.elapsed().as_secs_f64() * 1000.0;

        let passes = if let (Some(ts), true) = (&timestamps, timed) {
            Some(ts.read_passes(device)?)
        } else {
            device.poll(wgpu::PollType::wait_indefinitely())?;
            None
        };
        if step >= WARMUP {
            upload_ms.push(up);
            ui_ms.push(ui);
            counted += usize::from(counting);
            if let Some(p) = passes {
                for (samples, ms) in pass_ms.iter_mut().zip(p) {
                    samples.push(ms);
                }
                convert_scale_ms.push(p[0] + p[1]);
                gpu_total_ms.push(p.iter().sum());
            }
        }
    }

    let name = case.name();
    let format = source.format_name();
    println!(
        "\n=== {name} Scaler::{scaler:?} ({FRAMES} frames, {SRC_W}x{SRC_H} {format} -> {TARGET_W}x{TARGET_H}, {counted} counted) ==="
    );
    print_summary("upload wall:", &mut upload_ms, true);
    print_summary("ui total:", &mut ui_ms, true);
    if timestamps.is_some() {
        for (name, samples) in PASS_NAMES.iter().zip(pass_ms.iter_mut()) {
            print_summary(&format!("gpu {name}:"), samples, false);
        }
        print_summary("gpu convert+scale:", &mut convert_scale_ms, false);
        print_summary("gpu sum:", &mut gpu_total_ms, true);
    } else {
        println!("  gpu timestamps: unsupported by adapter");
    }
    if image.is_some() {
        measure_subtitle_upload(device, queue, "set cue box:", SUB_CANVAS, SUB_CUE)?;
        let full = Rect {
            x: 0,
            y: 0,
            width: FULL_CANVAS.0,
            height: FULL_CANVAS.1,
        };
        measure_subtitle_upload(device, queue, "set full 4K box:", FULL_CANVAS, full)?;
        for (label, size, content) in [
            ("cue box", SUB_CANVAS, SUB_CUE),
            ("full 4K box", FULL_CANVAS, full),
        ] {
            let to = (target, output);
            measure_subtitle_draw(device, queue, renderer, to, label, size, content)?;
        }
    }
    Ok(())
}

fn measure_staged(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut Renderer,
    target: &wgpu::Texture,
    frame: &SourceFrame<'_>,
    scaler: Scaler,
) -> Result<(), Box<dyn Error>> {
    let staging = Staging::new(device, frame.format, frame.width, frame.height, 6)?;
    let output = Output::new(scaler, Encoding::Srgb8);
    let timestamps = Timestamps::new(device, queue, "measure staged timestamps");
    let mut write_ms = Vec::with_capacity(FRAMES);
    let mut ui_ms = Vec::with_capacity(FRAMES);
    let mut gpu_total_ms = Vec::with_capacity(FRAMES);
    // The `sub` case leaves its subtitles on the renderer.
    renderer.set_subtitles(device, queue, None)?;

    for step in 0..(WARMUP + FRAMES) {
        let w0 = Instant::now();
        let slot = staging.write(frame)?;
        let write_dur = w0.elapsed().as_secs_f64() * 1000.0;

        let u0 = Instant::now();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.upload_staged(device, queue, &mut encoder, slot);
        let timed = if let Some(ts) = &timestamps {
            ts.draw_and_resolve(device, renderer, &mut encoder, target, output)?
        } else {
            renderer.draw(device, &mut encoder, target, output)?;
            false
        };
        queue.submit([encoder.finish()]);
        let ui_dur = u0.elapsed().as_secs_f64() * 1000.0;

        let passes = if let (Some(ts), true) = (&timestamps, timed) {
            Some(ts.read_passes(device)?)
        } else {
            device.poll(wgpu::PollType::wait_indefinitely())?;
            None
        };
        if step >= WARMUP {
            write_ms.push(write_dur);
            ui_ms.push(ui_dur);
            if let Some(p) = passes {
                gpu_total_ms.push(p.iter().sum());
            }
        }
    }

    println!("\n=== Staged Scaler::{scaler:?} (6-slot ring, {FRAMES} frames) ===");
    print_summary("video write:", &mut write_ms, true);
    print_summary("ui total:", &mut ui_ms, true);
    if timestamps.is_some() {
        print_summary("gpu sum:", &mut gpu_total_ms, true);
    }
    Ok(())
}

/// Two 4K textures and copies from one to the other: work that keeps the GPU busy.
fn submit_4k_copies(device: &wgpu::Device, queue: &wgpu::Queue, textures: &[wgpu::Texture; 2]) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    for _ in 0..ART_COPIES {
        encoder.copy_texture_to_texture(
            textures[0].as_image_copy(),
            textures[1].as_image_copy(),
            textures[0].size(),
        );
    }
    queue.submit([encoder.finish()]);
}

/// What the GPU has finished with: the textures that left the cache, and upload buffers.
type Retired = (Vec<wgpu::Texture>, Vec<wgpu::Buffer>);

/// A staged picture and the milliseconds that staging it took.
type Fed = (StagedPicture, f64);

/// Times what the UI thread does for one frame's worth of `count` pictures, 60 frames a second. The pictures come from
/// `ready`, staged by another thread. The GPU is waited for only when [`ART_OPEN_FRAMES`] frames are open, and outside
/// the clock, as a swapchain holds a program back. A submit also frees what earlier frames are done with (wgpu 30.0.2
/// does that in `Queue::submit`), as in the app, so that work is in the times. With `free_on`, the textures and upload
/// buffers that are done with are sent there instead, and the thread at its other end frees them.
fn measure_art_frames(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    count: u32,
    ready: &Receiver<Fed>,
    free_on: Option<&Sender<Option<Retired>>>,
    busy: Option<&[wgpu::Texture; 2]>,
) -> Result<(), Box<dyn Error>> {
    let mut stage_ms = Vec::with_capacity(ART_FRAMES * count as usize);
    let mut ui_ms = Vec::with_capacity(ART_FRAMES);
    let mut copies_ms = Vec::with_capacity(ART_FRAMES);
    let mut pictures_ms = Vec::with_capacity(ART_FRAMES);
    // The textures of the last frame, and those that left the cache with it: dropped a frame later, and only when the
    // GPU is done (plan, decision D13). The upload buffers of the last frame, when another thread frees them.
    let (mut shown, mut left, mut buffers) = (Vec::new(), Vec::new(), Vec::new());
    // The submissions that are not reported done yet, the oldest first.
    let mut open = VecDeque::new();
    let done = Arc::new(AtomicUsize::new(0));
    let mut waits = 0;
    for step in 0..(WARMUP + ART_FRAMES) {
        while open.len() > step - done.load(Ordering::Relaxed) {
            open.pop_front();
        }
        if open.len() >= ART_OPEN_FRAMES
            && let Some(oldest) = open.pop_front()
        {
            // With a limit, so that a hang ends the run.
            device.poll(wgpu::PollType::Wait {
                submission_index: Some(oldest),
                timeout: Some(Duration::from_secs(5)),
            })?;
            waits += 1;
        }
        thread::sleep(ART_FRAME);
        let mut pictures = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (picture, took) = ready.recv_timeout(Duration::from_secs(5))?;
            pictures.push(picture);
            if step >= WARMUP {
                stage_ms.push(took);
            }
        }

        let t0 = Instant::now();
        // The video's work, which the same thread submits. Whichever submit comes first frees.
        if let Some(textures) = busy {
            submit_4k_copies(device, queue, textures);
        }
        let t1 = Instant::now();
        let retired = (
            mem::replace(&mut left, mem::take(&mut shown)),
            mem::take(&mut buffers),
        );
        match free_on.cloned() {
            Some(free_on) => queue.on_submitted_work_done(move || {
                // Refused when the measuring has ended with an error, and what is done with is dropped here then.
                let _ = free_on.send(Some(retired));
            }),
            None => queue.on_submitted_work_done(move || drop(retired)),
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        for picture in pictures {
            let (texture, buffer) = picture.record(&mut encoder);
            shown.push(texture);
            if free_on.is_some() {
                buffers.push(buffer);
            }
        }
        let submitted = queue.submit([encoder.finish()]);
        let t2 = Instant::now();
        open.push_back(submitted);
        let counter = Arc::clone(&done);
        queue.on_submitted_work_done(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        if step >= WARMUP {
            ui_ms.push((t2 - t0).as_secs_f64() * 1000.0);
            copies_ms.push((t1 - t0).as_secs_f64() * 1000.0);
            pictures_ms.push((t2 - t1).as_secs_f64() * 1000.0);
        }
    }
    device.poll(wgpu::PollType::wait_indefinitely())?;
    print_summary("ui frame:", &mut ui_ms, true);
    if busy.is_some() {
        print_summary("of it the 4K copies:", &mut copies_ms, true);
        print_summary("of it the pictures:", &mut pictures_ms, true);
    }
    if count > 0 {
        print_summary("worker stage each:", &mut stage_ms, true);
    }
    println!("  frames that waited for the GPU: {waits}");
    Ok(())
}

/// One run of [`measure_art_frames`] beside the threads of the app: one that stages what the frames take, two that stage
/// with a pause as long as decoding, and, with `elsewhere`, one that frees.
fn measure_art_beside_threads(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: (u32, u32),
    count: u32,
    elsewhere: bool,
    busy: Option<&[wgpu::Texture; 2]>,
) -> Result<(), Box<dyn Error>> {
    let pixels: Vec<u8> = (0..=u8::MAX)
        .cycle()
        .take(size.0 as usize * size.1 as usize * 4)
        .collect();
    // Refused only for a lost device, which the measuring thread reports.
    let stage = || StagedPicture::new(device, size.0, size.1, &pixels);
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    drop(stage());
                    thread::sleep(ART_DECODE);
                }
            });
        }
        let (feed, ready) = mpsc::sync_channel::<Fed>(count as usize);
        if count > 0 {
            scope.spawn(move || {
                loop {
                    let t0 = Instant::now();
                    let Ok(picture) = stage() else { break };
                    // Refused when the measuring has ended.
                    if feed
                        .send((picture, t0.elapsed().as_secs_f64() * 1000.0))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        let (free_on, retired) = mpsc::channel::<Option<Retired>>();
        scope.spawn(move || {
            while let Ok(Some(done_with)) = retired.recv() {
                drop(done_with);
            }
        });
        let measured = measure_art_frames(
            device,
            queue,
            count,
            &ready,
            elsewhere.then_some(&free_on),
            busy,
        );
        // The other threads end with these. After an error a callback can still be waiting with a sender, so the freeing
        // thread is told to end and does not wait for all senders to go.
        stop.store(true, Ordering::Relaxed);
        drop(ready);
        let _ = free_on.send(None);
        measured
    })
}

/// The `art` case: posters, list rows and one backdrop, on an idle and a busy GPU, with what is done with freed on the
/// frame's thread and on another one.
fn measure_art(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), Box<dyn Error>> {
    let copy_texture = || {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("measure 4K copy"),
            size: wgpu::Extent3d {
                width: SRC_W,
                height: SRC_H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    };
    let copies = [copy_texture(), copy_texture()];
    let in_a_frame =
        |width: u32, height: u32| (ART_FRAME_BYTES / (width * height * 4)).min(ART_FRAME_PICTURES);
    let shapes = [
        // The frame itself: an empty submit and its callbacks, beside threads that stage rows. No count goes below it.
        ("pictures (the frame alone)", (64, 96), 0),
        ("posters", (200, 300), in_a_frame(200, 300)),
        ("list rows", (64, 96), in_a_frame(64, 96)),
        ("backdrop", (1920, 1080), 1),
    ];
    for (name, size, count) in shapes {
        for (load, busy) in [("idle GPU", None), ("4K copies", Some(&copies))] {
            for (freed, elsewhere) in [("this thread", false), ("another thread", true)] {
                println!(
                    "\n=== art: {count} {name} of {} x {}, {load}, freed on {freed} ({ART_FRAMES} frames) ===",
                    size.0, size.1
                );
                measure_art_beside_threads(device, queue, size, count, elsewhere, busy)?;
            }
        }
    }
    println!(
        "\nNot in these times: Slint's own work for new textures, a Skia image for each element and the transition."
    );
    Ok(())
}

fn open_device() -> Result<(wgpu::Device, wgpu::Queue), Box<dyn Error>> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapters = block_on(instance.enumerate_adapters(wgpu::Backends::PRIMARY));
    if adapters.is_empty() {
        return Err("no primary GPU adapter found".into());
    }
    println!("Adapters (in driver order):");
    for (i, adapter) in adapters.iter().enumerate() {
        let info = adapter.get_info();
        println!(
            "  [{i}] {} ({:?}, {:?}, driver: {})",
            info.name, info.backend, info.device_type, info.driver_info
        );
    }
    let adapter = &adapters[0];
    let info = adapter.get_info();
    println!(
        "Using: {} ({:?}, {:?})",
        info.name, info.backend, info.device_type
    );
    let pair = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("koma-render measure"),
        required_features: adapter.features()
            & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TEXTURE_FORMAT_16BIT_NORM),
        ..wgpu::DeviceDescriptor::default()
    }))?;
    Ok(pair)
}

/// The colour description used by the planar and semi-planar cases: BT.2020 PQ or BT.709 SDR, both limited range.
fn frame_colour(pq: bool) -> ColourDescription {
    if pq {
        ColourDescription {
            matrix: ColourMatrix::Bt2020Ncl,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt2020,
            transfer: ColourTransfer::Pq,
            chroma: ChromaLocation::TopLeft,
        }
    } else {
        ColourDescription {
            matrix: ColourMatrix::Bt709,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt709,
            transfer: ColourTransfer::Bt709,
            chroma: ChromaLocation::Left,
        }
    }
}

/// Static HDR metadata used by the planar and semi-planar cases: 1000/400 `MaxCLL`/`MaxFALL` for PQ, none for SDR.
fn frame_hdr(pq: bool) -> HdrMetadata {
    HdrMetadata {
        content_light: pq.then_some(ContentLight {
            max_cll: 1000,
            max_fall: 400,
        }),
        mastering: None,
    }
}

fn make_frame(planes: &[Vec<u8>; 3], strides: [usize; 3], pq: bool) -> SourceFrame<'_> {
    SourceFrame {
        format: PixelFormat::Yuv420p10,
        width: SRC_W,
        height: SRC_H,
        planes: [
            Plane {
                data: &planes[0],
                stride: strides[0],
            },
            Plane {
                data: &planes[1],
                stride: strides[1],
            },
            Plane {
                data: &planes[2],
                stride: strides[2],
            },
        ],
        sample_aspect: (1, 1),
        colour: frame_colour(pq),
        hdr: frame_hdr(pq),
    }
}

/// Wraps the 4K semi-planar buffers in a [`SemiPlanarFrame`] covering the full coded size with the planar case's
/// colour description and HDR metadata.
fn make_semi_frame(
    format: SemiPlanarFormat,
    planes: &[Vec<u8>; 2],
    strides: [usize; 2],
    pq: bool,
) -> SemiPlanarFrame<'_> {
    SemiPlanarFrame {
        format,
        coded_width: SRC_W,
        coded_height: SRC_H,
        crop: CropRect::full(SRC_W, SRC_H),
        y_plane: Plane {
            data: &planes[0],
            stride: strides[0],
        },
        uv_plane: Plane {
            data: &planes[1],
            stride: strides[1],
        },
        sample_aspect: (1, 1),
        colour: frame_colour(pq),
        hdr: frame_hdr(pq),
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let (device, queue) = open_device()?;
    // Before the video frames are made, which it does not need.
    if std::env::args().nth(1).as_deref() == Some("art") {
        return measure_art(&device, &queue);
    }
    let (planes, strides) = make_4k_hdr10_planes();
    let frame = make_frame(&planes, strides, true);
    let sdr_frame = make_frame(&planes, strides, false);
    let (nv12_planes, nv12_strides) = make_4k_semi_planar_planes(SemiPlanarFormat::Nv12);
    let nv12_frame = make_semi_frame(SemiPlanarFormat::Nv12, &nv12_planes, nv12_strides, false);
    let (p010_planes, p010_strides) = make_4k_semi_planar_planes(SemiPlanarFormat::P010);
    let p010_frame = make_semi_frame(SemiPlanarFormat::P010, &p010_planes, p010_strides, true);
    let p010_sdr_frame = make_semi_frame(SemiPlanarFormat::P010, &p010_planes, p010_strides, false);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("measure target"),
        size: wgpu::Extent3d {
            width: TARGET_W,
            height: TARGET_H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let glass_dims = glass_size((TARGET_W, TARGET_H));
    let glass = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("measure glass"),
        size: wgpu::Extent3d {
            width: glass_dims.0,
            height: glass_dims.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });

    // `measure <case> [bicubic|bilinear]` runs one direct-upload case alone, so that every case starts from the same GPU
    // clock and temperature state; with no arguments all cases and the staged runs follow one another.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cases = match args.first() {
        Some(arg) => vec![Case::parse(arg)?],
        None => Case::ALL.to_vec(),
    };
    let scalers = match args.get(1).map(String::as_str) {
        None => vec![Scaler::Bicubic, Scaler::Bilinear],
        Some("bicubic") => vec![Scaler::Bicubic],
        Some("bilinear") => vec![Scaler::Bilinear],
        Some(other) => return Err(format!("unknown scaler {other}").into()),
    };
    let mut renderer = Renderer::new(&device);
    for &scaler in &scalers {
        for &case in &cases {
            let source = match case {
                Case::Sdr | Case::SdrGlow => Source::Planar(&sdr_frame),
                Case::SemiSdr | Case::SemiSdrGlow => Source::Semi(&nv12_frame),
                Case::SemiPq | Case::SemiPqGlow => Source::Semi(&p010_frame),
                Case::Semi10Sdr | Case::Semi10SdrGlow => Source::Semi(&p010_sdr_frame),
                Case::PqCounting | Case::PqNotCounting | Case::PqGlowGlass | Case::PqSubtitles => {
                    Source::Planar(&frame)
                }
            };
            measure_scaler(
                &device,
                &queue,
                &mut renderer,
                (&target, &glass),
                source,
                scaler,
                case,
            )?;
        }
    }
    if !args.is_empty() {
        return Ok(());
    }
    for scaler in [Scaler::Bicubic, Scaler::Bilinear] {
        measure_staged(&device, &queue, &mut renderer, &target, &frame, scaler)?;
    }
    Ok(())
}
