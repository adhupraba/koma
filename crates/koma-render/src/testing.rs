//! GPU test harness and `f64` CPU reference for `koma-render` (ADR-0045).

use std::future::Future;
use std::io::Write;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::Instant;

use koma_core::hw::{CropRect, SemiPlanarFormat};
use koma_core::{ColourDescription, ColourMatrix, ColourRange, ColourTransfer, PixelFormat};

use crate::ambient::{self, AMBIENT_SIZE};
use crate::blur;
use crate::colour::{self, Matrix, Resolved, Transfer};
use crate::frame::{Plane, SemiPlanarFrame, SourceFrame};
use crate::layout;
use crate::peak::HISTOGRAM_BINS;
use crate::renderer::{Encoding, Output, Renderer, Scaler};
use crate::subtitles::SubtitleImage;
use crate::tonemap::{self, Curve};
use crate::transfer;

struct ThreadWaker(Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

/// Shared test GPU device and queue on the first adapter of the primary backends (`Vulkan`, `Metal`, `Dx12`).
///
/// Panics with the list of adapters when none exists (ADR-0045: GPU tests never skip).
pub(crate) fn device() -> &'static (wgpu::Device, wgpu::Queue) {
    static DEVICE: OnceLock<(wgpu::Device, wgpu::Queue)> = OnceLock::new();
    DEVICE.get_or_init(|| {
        let started = Instant::now();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapters = block_on(instance.enumerate_adapters(wgpu::Backends::PRIMARY));
        assert!(
            !adapters.is_empty(),
            "no primary-backend GPU adapter found (Backends::PRIMARY)"
        );
        let adapter = &adapters[0];
        let info = adapter.get_info();
        let want = wgpu::Features::TIMESTAMP_QUERY
            | wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
            | wgpu::Features::TEXTURE_FORMAT_NV12
            | wgpu::Features::TEXTURE_FORMAT_P010;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("koma-render test device"),
            required_features: adapter.features() & want,
            ..wgpu::DeviceDescriptor::default()
        }))
        .expect("failed to create wgpu test device");
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let _ = writeln!(
            std::io::stderr(),
            "koma-render test device: {} ({:?}, {:?}) in {elapsed_ms:.1} ms",
            info.name,
            info.backend,
            info.device_type
        );
        (device, queue)
    })
}

/// Converts an IEEE-754 binary16 bit pattern to `f32`.
pub(crate) fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = (bits >> 10) & 0x1F;
    let frac = bits & 0x03FF;
    match exp {
        0 if frac == 0 => f32::from_bits(sign),
        0 => {
            let value = f32::from(frac) * 2.0_f32.powi(-24);
            if sign != 0 { -value } else { value }
        }
        31 => f32::from_bits(sign | (0xFF << 23) | (u32::from(frac) << 13)),
        _ => f32::from_bits(sign | ((u32::from(exp) + 112) << 23) | (u32::from(frac) << 13)),
    }
}

/// Creates an `Rgba8Unorm` target texture suitable for rendering and read-back.
pub(crate) fn make_rgba8_target(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test rgba8 target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn read_texture_rows(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    bytes_per_pixel: u32,
) -> (Vec<u8>, usize) {
    let width = texture.width();
    let height = texture.height();
    let row_bytes = width * bytes_per_pixel;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_row = row_bytes.div_ceil(align) * align;
    let buffer_size = u64::from(padded_row) * u64::from(height);
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test readback buffer"),
        size: buffer_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("test readback encoder"),
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);

    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("device poll failed");
    rx.recv()
        .expect("map callback dropped")
        .expect("map_async failed");

    let bytes = slice
        .get_mapped_range()
        .expect("get_mapped_range failed")
        .to_vec();
    staging.unmap();
    (bytes, padded_row as usize)
}

/// Copies an `Rgba16Float` texture back to CPU memory as row-major `[f32; 4]` pixels.
pub(crate) fn read_rgba16f(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
) -> Vec<[f32; 4]> {
    let width = texture.width() as usize;
    let height = texture.height() as usize;
    let (bytes, padded_row) = read_texture_rows(device, queue, texture, 8);
    let mut pixels = Vec::with_capacity(width * height);
    for row in 0..height {
        let start = row * padded_row;
        for col in 0..width {
            let off = start + col * 8;
            pixels.push([
                f16_to_f32(u16::from_le_bytes([bytes[off], bytes[off + 1]])),
                f16_to_f32(u16::from_le_bytes([bytes[off + 2], bytes[off + 3]])),
                f16_to_f32(u16::from_le_bytes([bytes[off + 4], bytes[off + 5]])),
                f16_to_f32(u16::from_le_bytes([bytes[off + 6], bytes[off + 7]])),
            ]);
        }
    }
    pixels
}

/// Copies `buffer` (which needs `COPY_SRC`) back to CPU memory as little-endian `u32` words, waiting for the GPU.
pub(crate) fn read_words(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
) -> Vec<u32> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test buffer readback"),
        size: buffer.size(),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, buffer.size());
    encoder.map_buffer_on_submit(&staging, wgpu::MapMode::Read, .., |result| {
        result.expect("buffer map failed");
    });
    queue.submit([encoder.finish()]);
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("device poll failed");
    let view = staging.get_mapped_range(..).expect("mapped buffer");
    view.chunks_exact(4)
        .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .collect()
}

/// Copies an `Rgba8Unorm` texture back to CPU memory as row-major `[u8; 4]` pixels.
pub(crate) fn read_rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
) -> Vec<[u8; 4]> {
    let width = texture.width() as usize;
    let height = texture.height() as usize;
    let (bytes, padded_row) = read_texture_rows(device, queue, texture, 4);
    let mut pixels = Vec::with_capacity(width * height);
    for row in 0..height {
        let start = row * padded_row;
        for col in 0..width {
            let off = start + col * 4;
            pixels.push([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
        }
    }
    pixels
}

/// Uploads `frame` to `renderer`, draws into a `target_size` `Rgba8Unorm` target, and reads back 8-bit RGBA.
pub(crate) fn render_on(
    renderer: &mut Renderer,
    frame: &SourceFrame<'_>,
    target_size: (u32, u32),
    output: Output,
) -> Vec<[u8; 4]> {
    let (device, queue) = device();
    renderer
        .upload(device, queue, frame)
        .expect("test frame upload failed");
    let target = make_rgba8_target(device, target_size.0, target_size.1);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("test full pipeline encoder"),
    });
    renderer
        .draw(device, &mut encoder, &target, output)
        .expect("test draw failed");
    queue.submit([encoder.finish()]);
    read_rgba8(device, queue, &target)
}

/// Uploads `frame` to `renderer`, draws into a `target_size` `Rgba8Unorm` target, and reads back 8-bit RGBA.
pub(crate) fn render_semi_planar_on(
    renderer: &mut Renderer,
    frame: &SemiPlanarFrame<'_>,
    target_size: (u32, u32),
    output: Output,
) -> Vec<[u8; 4]> {
    let (device, queue) = device();
    renderer
        .upload_semi_planar(device, queue, frame)
        .expect("test semi-planar upload failed");
    let target = make_rgba8_target(device, target_size.0, target_size.1);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("test semi-planar pipeline encoder"),
    });
    renderer
        .draw(device, &mut encoder, &target, output)
        .expect("test draw failed");
    queue.submit([encoder.finish()]);
    read_rgba8(device, queue, &target)
}

/// Uploads `frame` to `renderer`, runs the pipeline, and reads back the intermediate linear `Rgba16Float` texture.
pub(crate) fn render_linear_on(renderer: &mut Renderer, frame: &SourceFrame<'_>) -> Vec<[f32; 4]> {
    let (device, queue) = device();
    renderer
        .upload(device, queue, frame)
        .expect("test frame upload failed");
    let target = make_rgba8_target(device, 1, 1);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("test convert encoder"),
    });
    renderer
        .draw(
            device,
            &mut encoder,
            &target,
            Output::new(Scaler::Bilinear, Encoding::Srgb8),
        )
        .expect("test draw failed");
    queue.submit([encoder.finish()]);
    let converted = renderer
        .converted_texture()
        .expect("converted texture exists after upload");
    read_rgba16f(device, queue, converted)
}

/// Bit depth and chroma subsampling shifts `(shift_x, shift_y)` for a supported planar YUV format.
pub(crate) fn format_params(format: PixelFormat) -> (u32, (u32, u32)) {
    let info = crate::textures::PlaneFormat::from_pixel_format(format)
        .expect("supported planar YUV test format");
    (info.bits, info.chroma_shift)
}

fn read_plane_sample(plane: Plane<'_>, bits: u32, x: u32, y: u32) -> f64 {
    let row = y as usize * plane.stride;
    if bits == 8 {
        f64::from(plane.data[row + x as usize])
    } else {
        let off = row + x as usize * 2;
        f64::from(u16::from_le_bytes([plane.data[off], plane.data[off + 1]]))
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // callers clamp to [0, u32::MAX]
fn f64_to_u32(value: f64) -> u32 {
    value as u32
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // callers clamp to [0, max_code <= 4095]
fn f64_to_u16(value: f64) -> u16 {
    value as u16
}

fn sample_chroma_bilinear(
    plane: Plane<'_>,
    bits: u32,
    chroma_dim: (u32, u32),
    shift: (u32, u32),
    siting: (f64, f64),
    x: u32,
    y: u32,
) -> f64 {
    let sx = f64::from(1_u32 << shift.0);
    let sy = f64::from(1_u32 << shift.1);
    let max_x = f64::from(chroma_dim.0 - 1);
    let max_y = f64::from(chroma_dim.1 - 1);
    let cx = ((f64::from(x) - 0.5 * (sx - 1.0) - siting.0) / sx).clamp(0.0, max_x);
    let cy = ((f64::from(y) - 0.5 * (sy - 1.0) - siting.1) / sy).clamp(0.0, max_y);
    let x0 = f64_to_u32(cx.floor());
    let y0 = f64_to_u32(cy.floor());
    let x1 = (x0 + 1).min(chroma_dim.0 - 1);
    let y1 = (y0 + 1).min(chroma_dim.1 - 1);
    let fx = cx - f64::from(x0);
    let fy = cy - f64::from(y0);

    let s00 = read_plane_sample(plane, bits, x0, y0);
    let s10 = read_plane_sample(plane, bits, x1, y0);
    let s01 = read_plane_sample(plane, bits, x0, y1);
    let s11 = read_plane_sample(plane, bits, x1, y1);
    let top = s00 + (s10 - s00) * fx;
    let bot = s01 + (s11 - s01) * fx;
    top + (bot - top) * fy
}

/// Computes one converted pixel of `frame` at `(x, y)` in `f64` (convert pass reference).
pub(crate) fn reference_convert_pixel(
    frame: &SourceFrame<'_>,
    resolved: &Resolved,
    x: u32,
    y: u32,
) -> [f64; 4] {
    convert_pixel_at_peak(frame, resolved, x, y, tonemap::source_peak(&frame.hdr))
}

/// The non-linear `R'G'B'` of `frame` at `(x, y)` in `f64`, before the transfer function.
fn rgb_prime_at(frame: &SourceFrame<'_>, resolved: &Resolved, x: u32, y: u32) -> [f64; 3] {
    let (bits, shift) = format_params(frame.format);
    let chroma_dim = (
        frame.width.div_ceil(1 << shift.0),
        frame.height.div_ceil(1 << shift.1),
    );
    let siting = (f64::from(resolved.chroma.x), f64::from(resolved.chroma.y));

    let luma = read_plane_sample(frame.planes[0], bits, x, y);
    let blue_chroma =
        sample_chroma_bilinear(frame.planes[1], bits, chroma_dim, shift, siting, x, y);
    let red_chroma = sample_chroma_bilinear(frame.planes[2], bits, chroma_dim, shift, siting, x, y);

    let (scale, offset) = colour::normalise(resolved.full_range, bits);
    let yuv = [
        luma * scale[0] + offset[0],
        blue_chroma * scale[1] + offset[1],
        red_chroma * scale[2] + offset[2],
    ];
    let m = colour::yuv_to_rgb(resolved.matrix);
    [
        m[0][0] * yuv[0] + m[0][1] * yuv[1] + m[0][2] * yuv[2],
        m[1][0] * yuv[0] + m[1][1] * yuv[1] + m[1][2] * yuv[2],
        m[2][0] * yuv[0] + m[2][1] * yuv[1] + m[2][2] * yuv[2],
    ]
}

/// The histogram signal of `frame` at `(x, y)` (step 5 design, section 7.4): `clamp(max(R', G', B'), 0, 1)`.
pub(crate) fn reference_signal(frame: &SourceFrame<'_>, x: u32, y: u32) -> f64 {
    let resolved = colour::resolve(&frame.colour, frame.format, frame.width, frame.height);
    let rgb = rgb_prime_at(frame, &resolved, x, y);
    rgb[0].max(rgb[1]).max(rgb[2]).clamp(0.0, 1.0)
}

/// The 1024-bin histogram of the signal of every pixel of `frame`, as the convert pass counts it.
pub(crate) fn reference_histogram(frame: &SourceFrame<'_>) -> [u32; HISTOGRAM_BINS] {
    let mut counts = [0; HISTOGRAM_BINS];
    for y in 0..frame.height {
        for x in 0..frame.width {
            let bin = f64_to_u32(reference_signal(frame, x, y) * 1024.0).min(1023);
            counts[bin as usize] += 1;
        }
    }
    counts
}

/// As [`reference_convert_pixel`], with PQ tone mapped for a source peak of `pq_peak` cd/m².
fn convert_pixel_at_peak(
    frame: &SourceFrame<'_>,
    resolved: &Resolved,
    x: u32,
    y: u32,
    pq_peak: f64,
) -> [f64; 4] {
    let rgb_prime = rgb_prime_at(frame, resolved, x, y);
    let linear = match resolved.transfer {
        Transfer::Bt1886 | Transfer::Srgb | Transfer::Linear => {
            rgb_prime.map(|c| transfer::to_linear(resolved.transfer, c))
        }
        Transfer::Pq => {
            let nits = rgb_prime.map(|c| transfer::to_linear(Transfer::Pq, c));
            Curve::new(pq_peak).apply(nits)
        }
        Transfer::Hlg => {
            let nits = transfer::hlg_to_display(rgb_prime);
            Curve::new(1000.0).apply(nits)
        }
    };
    let g = colour::gamut_to_bt709(resolved.primaries);
    let bt709 = [
        g[0][0] * linear[0] + g[0][1] * linear[1] + g[0][2] * linear[2],
        g[1][0] * linear[0] + g[1][1] * linear[1] + g[1][2] * linear[2],
        g[2][0] * linear[0] + g[2][1] * linear[1] + g[2][2] * linear[2],
    ];
    let clipped = colour::soft_clip(bt709);
    [clipped[0], clipped[1], clipped[2], 1.0]
}

/// The 48 × 24 ambient copy of a `size` picture whose linear light at `(x, y)` is `light(x, y)`: each cell the average
/// of the pixels that belong to it, or the pixel at its centre when none does (step 5 design, section 7.5).
fn ambient_of(size: (u32, u32), light: impl Fn(u32, u32) -> [f64; 3]) -> Vec<[f64; 3]> {
    let cells = (AMBIENT_SIZE.0 * AMBIENT_SIZE.1) as usize;
    let mut sums = vec![[0.0; 3]; cells];
    let mut counts = vec![0_u32; cells];
    for y in 0..size.1 {
        for x in 0..size.0 {
            let (cx, cy) = ambient::cell_of(size, (x, y));
            let cell = (cy * AMBIENT_SIZE.0 + cx) as usize;
            let px = light(x, y);
            for c in 0..3 {
                sums[cell][c] += px[c];
            }
            counts[cell] += 1;
        }
    }
    (0..AMBIENT_SIZE.1)
        .flat_map(|cy| (0..AMBIENT_SIZE.0).map(move |cx| (cx, cy)))
        .zip(sums.iter().zip(&counts))
        .map(|(cell, (sum, &count))| {
            if count == 0 {
                let (x, y) = ambient::centre_pixel(size, cell);
                light(x, y)
            } else {
                sum.map(|s| s / f64::from(count))
            }
        })
        .collect()
}

/// The `f64` ambient copy of `frame` (tone mapped for its static peak), without keeping the converted picture.
pub(crate) fn reference_ambient(frame: &SourceFrame<'_>) -> Vec<[f64; 3]> {
    let resolved = colour::resolve(&frame.colour, frame.format, frame.width, frame.height);
    let peak = tonemap::source_peak(&frame.hdr);
    ambient_of((frame.width, frame.height), |x, y| {
        let px = convert_pixel_at_peak(frame, &resolved, x, y, peak);
        [px[0], px[1], px[2]]
    })
}

/// The glow's linear light at pixel `(x, y)` of a `target`-sized picture at the caller's `level`: the ambient `copy`
/// enlarged with the cubic B-spline, then blended as the mock-up does (step 5 design, section 7.5).
pub(crate) fn reference_glow(
    copy: &[[f64; 3]],
    target: (u32, u32),
    level: f32,
    x: u32,
    y: u32,
) -> [f64; 3] {
    ambient::glow(level, enlarged(copy, target, x, y))
}

/// The ambient `copy` enlarged with the cubic B-spline to pixel `(x, y)` of a `target`-sized picture.
fn enlarged(copy: &[[f64; 3]], target: (u32, u32), x: u32, y: u32) -> [f64; 3] {
    let (cw, ch) = AMBIENT_SIZE;
    let u = (f64::from(x) + 0.5) * f64::from(cw) / f64::from(target.0) - 0.5;
    let v = (f64::from(y) + 0.5) * f64::from(ch) / f64::from(target.1) - 0.5;
    let (bx, by) = (floor_i64(u), floor_i64(v));
    let (wx, wy) = (
        ambient::bspline(u - u.floor()),
        ambient::bspline(v - v.floor()),
    );
    let mut out = [0.0; 3];
    for (j, weight_y) in (-1_i64..=2).zip(wy) {
        let row = clamp_idx(by + j, ch);
        for (i, weight_x) in (-1_i64..=2).zip(wx) {
            let texel = copy[row * cw as usize + clamp_idx(bx + i, cw)];
            for c in 0..3 {
                out[c] += weight_y * weight_x * texel[c];
            }
        }
    }
    out
}

/// Computes every converted pixel of `frame` in `f64`.
pub(crate) fn reference_linear(frame: &SourceFrame<'_>) -> Vec<[f64; 4]> {
    linear_at_peak(frame, tonemap::source_peak(&frame.hdr))
}

fn linear_at_peak(frame: &SourceFrame<'_>, pq_peak: f64) -> Vec<[f64; 4]> {
    let resolved = colour::resolve(&frame.colour, frame.format, frame.width, frame.height);
    let mut out = Vec::with_capacity((frame.width * frame.height) as usize);
    for y in 0..frame.height {
        for x in 0..frame.width {
            out.push(convert_pixel_at_peak(frame, &resolved, x, y, pq_peak));
        }
    }
    out
}

fn fract(v: f64) -> f64 {
    v - v.floor()
}

/// Interleaved gradient noise in `[0, 1)` for pixel `(x, y)` (step 5 design, section 5.3).
pub(crate) fn ign(x: u32, y: u32) -> f64 {
    fract(52.982_918_9 * fract(0.067_110_56 * f64::from(x) + 0.005_837_15 * f64::from(y)))
}

fn catmull_rom(t: f64) -> [f64; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        0.5 * (-t + 2.0 * t2 - t3),
        0.5 * (2.0 - 5.0 * t2 + 3.0 * t3),
        0.5 * (t + 4.0 * t2 - 3.0 * t3),
        0.5 * (-t2 + t3),
    ]
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to [0, 255]
fn f64_to_u8(v: f64) -> u8 {
    v as u8
}

#[allow(clippy::cast_possible_truncation)] // clamped index fits in i64
fn floor_i64(v: f64) -> i64 {
    v.floor() as i64
}

#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)] // clamped to 0..len
fn clamp_idx(i: i64, len: u32) -> usize {
    i.clamp(0, i64::from(len - 1)) as usize
}

/// Computes the full `f64` reference 8-bit sRGB output (convert → scale + letterbox → sRGB encode + IGN dither).
pub(crate) fn reference(
    frame: &SourceFrame<'_>,
    target_size: (u32, u32),
    output: Output<'_>,
) -> Vec<[u8; 4]> {
    reference_at_peak(frame, target_size, output, tonemap::source_peak(&frame.hdr))
}

/// As [`reference`], with PQ tone mapped for a source peak of `pq_peak` cd/m² (the dynamic peak of a draw).
pub(crate) fn reference_at_peak(
    frame: &SourceFrame<'_>,
    target_size: (u32, u32),
    output: Output<'_>,
    pq_peak: f64,
) -> Vec<[u8; 4]> {
    let scaled = scaled_at_peak(frame, target_size, output.scaler, pq_peak);
    encode_and_dither(&scaled, target_size, output.encoding)
}

/// As [`reference`], with the subtitle canvas `image` blended into the scaled picture.
pub(crate) fn reference_with_subtitles(
    frame: &SourceFrame<'_>,
    target_size: (u32, u32),
    output: Output<'_>,
    image: &SubtitleImage<'_>,
) -> Vec<[u8; 4]> {
    let peak = tonemap::source_peak(&frame.hdr);
    let mut scaled = scaled_at_peak(frame, target_size, output.scaler, peak);
    blend_subtitles(&mut scaled, target_size, image);
    encode_and_dither(&scaled, target_size, output.encoding)
}

/// Blends the canvas `image`, stretched over the whole `target`, into the linear picture `scaled` (row-major).
/// Reads every pixel of the image and ignores its content box, so a wrong upload or scissor box shows as a
/// difference. The four nearest canvas pixels are mixed as stored (premultiplied and sRGB encoded), then the colour
/// is un-premultiplied, decoded and laid over the picture in linear light.
fn blend_subtitles(scaled: &mut [[f64; 3]], target: (u32, u32), image: &SubtitleImage<'_>) {
    let texel = |x: usize, y: usize, c: usize| {
        f64::from(image.pixels[(y * image.width as usize + x) * 4 + c]) / 255.0
    };
    // The canvas position that target pixel `t` of a side of `to` pixels samples on a canvas side of `from`.
    let position =
        |t: u32, from: u32, to: u32| (f64::from(t) + 0.5) * f64::from(from) / f64::from(to) - 0.5;
    for y in 0..target.1 {
        let v = position(y, image.height, target.1);
        let y0 = clamp_idx(floor_i64(v), image.height);
        let y1 = clamp_idx(floor_i64(v) + 1, image.height);
        let fy = v - v.floor();
        for x in 0..target.0 {
            let u = position(x, image.width, target.0);
            let x0 = clamp_idx(floor_i64(u), image.width);
            let x1 = clamp_idx(floor_i64(u) + 1, image.width);
            let fx = u - u.floor();
            let mixed: [f64; 4] = std::array::from_fn(|c| {
                let top = texel(x0, y0, c) + (texel(x1, y0, c) - texel(x0, y0, c)) * fx;
                let bottom = texel(x0, y1, c) + (texel(x1, y1, c) - texel(x0, y1, c)) * fx;
                top + (bottom - top) * fy
            });
            let [red, green, blue, alpha] = mixed;
            if alpha > 0.0 {
                let pixel = &mut scaled[(y * target.0 + x) as usize];
                for (dst, premultiplied) in pixel.iter_mut().zip([red, green, blue]) {
                    let colour =
                        transfer::to_linear(Transfer::Srgb, (premultiplied / alpha).min(1.0));
                    *dst = colour * alpha + *dst * (1.0 - alpha);
                }
            }
        }
    }
}

/// The reference up to the scale pass: the linear picture of `frame` letterboxed into `target_size`.
fn scaled_at_peak(
    frame: &SourceFrame<'_>,
    target_size: (u32, u32),
    scaler: Scaler,
    pq_peak: f64,
) -> Vec<[f64; 3]> {
    let linear = linear_at_peak(frame, pq_peak);
    let src_w = frame.width;
    let src_h = frame.height;
    let rect = layout::letterbox((src_w, src_h), frame.sample_aspect, target_size)
        .expect("non-empty frame and target");
    let (tw, th) = target_size;

    match scaler {
        Scaler::Bilinear => {
            let mut out = vec![[0.0; 3]; (tw * th) as usize];
            for ly in 0..rect.height {
                let v = ((f64::from(ly) + 0.5) * f64::from(src_h) / f64::from(rect.height) - 0.5)
                    .clamp(0.0, f64::from(src_h - 1));
                let y0 = f64_to_u32(v.floor());
                let y1 = (y0 + 1).min(src_h - 1);
                let fy = v - f64::from(y0);
                for lx in 0..rect.width {
                    let u = ((f64::from(lx) + 0.5) * f64::from(src_w) / f64::from(rect.width)
                        - 0.5)
                        .clamp(0.0, f64::from(src_w - 1));
                    let x0 = f64_to_u32(u.floor());
                    let x1 = (x0 + 1).min(src_w - 1);
                    let fx = u - f64::from(x0);
                    let p00 = linear[(y0 * src_w + x0) as usize];
                    let p10 = linear[(y0 * src_w + x1) as usize];
                    let p01 = linear[(y1 * src_w + x0) as usize];
                    let p11 = linear[(y1 * src_w + x1) as usize];
                    let rgb = std::array::from_fn(|c| {
                        let top = p00[c] + (p10[c] - p00[c]) * fx;
                        let bot = p01[c] + (p11[c] - p01[c]) * fx;
                        top + (bot - top) * fy
                    });
                    out[((rect.y + ly) * tw + (rect.x + lx)) as usize] = rgb;
                }
            }
            out
        }
        Scaler::Bicubic => {
            // Pass 1: horizontal Catmull-Rom into (rect.width, src_h).
            let mut horiz = vec![[0.0; 3]; (rect.width * src_h) as usize];
            for y in 0..src_h {
                for lx in 0..rect.width {
                    let u = (f64::from(lx) + 0.5) * f64::from(src_w) / f64::from(rect.width) - 0.5;
                    let base = floor_i64(u);
                    let w = catmull_rom(u - u.floor());
                    let mut acc = [0.0; 3];
                    for (tap, weight) in (-1_i64..=2).zip(w) {
                        let sx = clamp_idx(base + tap, src_w);
                        let px = linear[y as usize * src_w as usize + sx];
                        for c in 0..3 {
                            acc[c] += weight * px[c];
                        }
                    }
                    horiz[(y * rect.width + lx) as usize] = acc;
                }
            }
            // Pass 2: vertical Catmull-Rom into target_size inside `rect`.
            let mut out = vec![[0.0; 3]; (tw * th) as usize];
            for ly in 0..rect.height {
                let v = (f64::from(ly) + 0.5) * f64::from(src_h) / f64::from(rect.height) - 0.5;
                let base = floor_i64(v);
                let w = catmull_rom(v - v.floor());
                for lx in 0..rect.width {
                    let mut acc = [0.0; 3];
                    for (tap, weight) in (-1_i64..=2).zip(w) {
                        let sy = clamp_idx(base + tap, src_h);
                        let px = horiz[sy * rect.width as usize + lx as usize];
                        for c in 0..3 {
                            acc[c] += weight * px[c];
                        }
                    }
                    out[((rect.y + ly) * tw + (rect.x + lx)) as usize] = acc;
                }
            }
            out
        }
    }
}

/// The reference's output pass: sRGB encodes the linear picture `scaled` and dithers it to 8 bits.
fn encode_and_dither(
    scaled: &[[f64; 3]],
    (tw, th): (u32, u32),
    encoding: Encoding,
) -> Vec<[u8; 4]> {
    let Encoding::Srgb8 = encoding;
    let mut out = Vec::with_capacity((tw * th) as usize);
    for y in 0..th {
        for x in 0..tw {
            let linear_px = scaled[(y * tw + x) as usize];
            let dither = (ign(x, y) - 0.5) / 255.0;
            let r = f64_to_u8(
                ((transfer::srgb_encode(linear_px[0]) + dither).clamp(0.0, 1.0) * 255.0).round(),
            );
            let g = f64_to_u8(
                ((transfer::srgb_encode(linear_px[1]) + dither).clamp(0.0, 1.0) * 255.0).round(),
            );
            let b = f64_to_u8(
                ((transfer::srgb_encode(linear_px[2]) + dither).clamp(0.0, 1.0) * 255.0).round(),
            );
            out.push([r, g, b, 255]);
        }
    }
    out
}

/// Verifies an 8-bit rendered image against the reference (max error <= 1 code value, mean <= 0.25).
pub(crate) fn assert_image_near(actual: &[[u8; 4]], expected: &[[u8; 4]], label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}: length mismatch");
    let mut sum_err = 0_u64;
    let mut max_err = 0_u8;
    for (idx, (&gpu, &cpu)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(gpu[3], cpu[3], "{label} px {idx}: alpha mismatch");
        for c in 0..3 {
            let err = gpu[c].abs_diff(cpu[c]);
            max_err = max_err.max(err);
            sum_err += u64::from(err);
            let g = gpu[c];
            let e = cpu[c];
            assert!(
                err <= 1,
                "{label} px {idx} ch {c}: gpu {g} vs ref {e} (err {err} > 1)"
            );
        }
    }
    #[allow(clippy::cast_precision_loss)] // pixel count is well within f64 exact integer range
    let mean = sum_err as f64 / (actual.len() * 3) as f64;
    assert!(
        mean <= 0.25,
        "{label}: mean channel error {mean:.4} > 0.25 (max {max_err})"
    );
}

/// One pixel of the glass reference: per channel the 8-bit code before rounding, and the slack in codes that the
/// bilinear sampler's sub-texel precision allows. The `1/256` figure assumes 8-bit sub-texel precision, measured on
/// RADV and NVIDIA; Vulkan only guarantees 4 bits [Verify].
#[derive(Clone, Copy, Debug)]
pub(crate) struct GlassCode {
    pub(crate) codes: [f64; 3],
    pub(crate) bound: f64,
}

/// One Gaussian pass of the glass reference along `horizontal` or vertically over a `size` image `src`, with
/// edge-clamped indices; returns the blurred image and, per pixel, `carried` blurred plus the sub-texel slack of this
/// pass: `1/256` of each folded pair's weight times the largest channel difference between the pair's two texels.
fn glass_blur(
    src: &[[f64; 3]],
    carried: &[f64],
    size: (u32, u32),
    sigma: f64,
    horizontal: bool,
) -> (Vec<[f64; 3]>, Vec<f64>) {
    let (weights, radius) = blur::weights(sigma);
    let (w, h) = size;
    let mut out = Vec::with_capacity(src.len());
    let mut bound = Vec::with_capacity(src.len());
    for y in 0..h {
        for x in 0..w {
            let at = |d: i64| {
                if horizontal {
                    y as usize * w as usize + clamp_idx(i64::from(x) + d, w)
                } else {
                    clamp_idx(i64::from(y) + d, h) * w as usize + x as usize
                }
            };
            let mut value = [0.0; 3];
            let mut slack = 0.0;
            for (distance, &weight) in (0_i64..).zip(&weights[..=radius]) {
                let sides = if distance == 0 { 1 } else { 2 };
                for d in [distance, -distance].into_iter().take(sides) {
                    for c in 0..3 {
                        value[c] += weight * src[at(d)][c];
                    }
                    slack += weight * carried[at(d)];
                }
            }
            let differs = |a: usize, b: usize| {
                (0..3)
                    .map(|c| (src[a][c] - src[b][c]).abs())
                    .fold(0.0, f64::max)
            };
            for (a, near) in (1_i64..).step_by(2).zip((1..=radius).step_by(2)) {
                let pair = weights[near] + weights[near + 1];
                slack += pair * (differs(at(a), at(a + 1)) + differs(at(-a), at(-a - 1))) / 256.0;
            }
            out.push(value);
            bound.push(slack);
        }
    }
    (out, bound)
}

/// The glass backdrop of a `target`-sized linear picture `scaled` (row-major, as the scale pass wrote it) for a blur of
/// `sigma_px` target pixels (step 5 design, section 7.6): the 4 × 4 average in linear light with edge-clamped pixels,
/// sRGB encoded, blurred by the unfolded Gaussian of a quarter of the sigma with edge-clamped indices, and dithered.
pub(crate) fn reference_glass(
    scaled: &[[f32; 4]],
    target: (u32, u32),
    sigma_px: f32,
) -> Vec<GlassCode> {
    let (tw, th) = target;
    let size = crate::glass::glass_size(target);
    let mut reduced = Vec::with_capacity((size.0 * size.1) as usize);
    for qy in 0..size.1 {
        for qx in 0..size.0 {
            let mut sum = [0.0; 3];
            for j in 0..4 {
                for i in 0..4 {
                    let (x, y) = ((4 * qx + i).min(tw - 1), (4 * qy + j).min(th - 1));
                    let px = scaled[(y * tw + x) as usize];
                    for c in 0..3 {
                        sum[c] += f64::from(px[c]);
                    }
                }
            }
            reduced.push(sum.map(|s| transfer::srgb_encode(s / 16.0)));
        }
    }
    let sigma = f64::from(sigma_px) / 4.0;
    let none = vec![0.0; reduced.len()];
    let (across, carried) = glass_blur(&reduced, &none, size, sigma, true);
    let (blurred, bound) = glass_blur(&across, &carried, size, sigma, false);
    (0..size.1)
        .flat_map(|y| (0..size.0).map(move |x| (x, y)))
        .zip(blurred.iter().zip(&bound))
        .map(|((x, y), (value, &slack))| {
            let dither = (ign(x, y) - 0.5) / 255.0;
            GlassCode {
                codes: value.map(|v| (v + dither).clamp(0.0, 1.0) * 255.0),
                bound: slack * 255.0,
            }
        })
        .collect()
}

/// Verifies a read-back glass texture against [`reference_glass`]: alpha opaque and every channel within one code plus
/// its sub-texel slack. The one code holds the final rounding (half a code) and the two `Rgba16Float` intermediates,
/// each within one `f16` step of an encoded value in 0 to 1 (2^-11, an eighth of a code). The measured bias is about
/// -0.1 code; the cause (round-toward-zero `f16` writes) is an inference, not checked against the Vulkan spec.
pub(crate) fn assert_glass_near(actual: &[[u8; 4]], expected: &[GlassCode], label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}: length mismatch");
    for (idx, (gpu, cpu)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(gpu[3], 255, "{label} px {idx}: alpha");
        for (c, (&got, &want)) in gpu[..3].iter().zip(&cpu.codes).enumerate() {
            let err = f64::from(got) - want;
            let limit = 1.0 + cpu.bound;
            assert!(
                err.abs() <= limit,
                "{label} px {idx} ch {c}: gpu {got} vs ref {want:.3} (limit {limit:.3})"
            );
        }
    }
}

/// Encodes an `[r, g, b]` triple in `[0, 1]` into `(Y, Cb, Cr)` integer codes for `(matrix, full_range, bits)`.
pub(crate) fn rgb_to_yuv_codes(
    rgb: [f64; 3],
    matrix: Matrix,
    full_range: bool,
    bits: u32,
) -> [u16; 3] {
    let (kr, kb) = match matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
        Matrix::Bt2020 => (0.2627, 0.0593),
    };
    let kg = 1.0 - kr - kb;
    let y = kr * rgb[0] + kg * rgb[1] + kb * rgb[2];
    let cb = (rgb[2] - y) / (2.0 * (1.0 - kb));
    let cr = (rgb[0] - y) / (2.0 * (1.0 - kr));
    let (scale, offset) = colour::normalise(full_range, bits);
    let max_code = f64::from((1_u32 << bits) - 1);
    let vals = [y, cb, cr];
    std::array::from_fn(|i| {
        f64_to_u16(
            ((vals[i] - offset[i]) / scale[i])
                .round()
                .clamp(0.0, max_code),
        )
    })
}

/// Owns the backing buffers for a synthetic planar YUV frame.
pub(crate) struct OwnedFrame {
    pub(crate) format: PixelFormat,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) buffers: [Vec<u8>; 3],
    pub(crate) strides: [usize; 3],
    pub(crate) sample_aspect: (u32, u32),
    pub(crate) colour: ColourDescription,
    pub(crate) hdr: koma_core::HdrMetadata,
}

impl OwnedFrame {
    /// Allocates zeroed planes with optional extra padding bytes per row.
    pub(crate) fn new(
        format: PixelFormat,
        width: u32,
        height: u32,
        colour: ColourDescription,
        extra_stride: usize,
    ) -> Self {
        let mut strides = [0_usize; 3];
        let mut buffers = [Vec::new(), Vec::new(), Vec::new()];
        for plane in 0..3 {
            let row_bytes = format.plane_row_bytes(plane, width).unwrap();
            let rows = format.plane_rows(plane, height).unwrap() as usize;
            let stride = row_bytes + extra_stride;
            strides[plane] = stride;
            buffers[plane] = vec![0_u8; stride * rows];
        }
        Self {
            format,
            width,
            height,
            buffers,
            strides,
            sample_aspect: (1, 1),
            colour,
            hdr: koma_core::HdrMetadata::default(),
        }
    }

    /// Writes one sample code into `plane` at `(x, y)`.
    pub(crate) fn set_sample(&mut self, plane: usize, x: u32, y: u32, code: u16) {
        let row = y as usize * self.strides[plane];
        if self.format.bytes_per_sample() == Some(1) {
            self.buffers[plane][row + x as usize] = u8::try_from(code).unwrap();
        } else {
            let off = row + x as usize * 2;
            self.buffers[plane][off..off + 2].copy_from_slice(&code.to_le_bytes());
        }
    }

    /// Fills an entire plane with a single sample code.
    pub(crate) fn fill_plane(&mut self, plane: usize, code: u16) {
        let width = self.format.plane_row_bytes(plane, self.width).unwrap()
            / self.format.bytes_per_sample().unwrap();
        let rows = self.format.plane_rows(plane, self.height).unwrap() as usize;
        let stride = self.strides[plane];
        if self.format.bytes_per_sample() == Some(1) {
            let byte = u8::try_from(code).unwrap();
            for r in 0..rows {
                self.buffers[plane][r * stride..r * stride + width].fill(byte);
            }
        } else {
            let bytes = code.to_le_bytes();
            for r in 0..rows {
                let row_slice = &mut self.buffers[plane][r * stride..r * stride + width * 2];
                for chunk in row_slice.chunks_exact_mut(2) {
                    chunk.copy_from_slice(&bytes);
                }
            }
        }
    }

    /// Borrows this owned frame as a [`SourceFrame`].
    pub(crate) fn as_source(&self) -> SourceFrame<'_> {
        SourceFrame {
            format: self.format,
            width: self.width,
            height: self.height,
            planes: [
                Plane {
                    data: &self.buffers[0],
                    stride: self.strides[0],
                },
                Plane {
                    data: &self.buffers[1],
                    stride: self.strides[1],
                },
                Plane {
                    data: &self.buffers[2],
                    stride: self.strides[2],
                },
            ],
            sample_aspect: self.sample_aspect,
            colour: self.colour,
            hdr: self.hdr,
        }
    }
}

/// Owns the backing buffers for a synthetic semi-planar (`NV12` or `P010`) frame with optional coded padding.
pub(crate) struct OwnedSemiPlanarFrame {
    pub(crate) format: SemiPlanarFormat,
    pub(crate) coded_width: u32,
    pub(crate) coded_height: u32,
    pub(crate) crop: CropRect,
    pub(crate) y_buf: Vec<u8>,
    pub(crate) y_stride: usize,
    pub(crate) uv_buf: Vec<u8>,
    pub(crate) uv_stride: usize,
    pub(crate) sample_aspect: (u32, u32),
    pub(crate) colour: ColourDescription,
    pub(crate) hdr: koma_core::HdrMetadata,
}

impl OwnedSemiPlanarFrame {
    /// Packs `visible` (must be `Yuv420p` for `Nv12` or `Yuv420p10` for `P010`) into `(coded_width, coded_height)`
    /// at `(crop.left, crop.top)` (even offsets), filling every texel outside `crop` with `padding_codes`.
    pub(crate) fn from_planar_with_padding(
        format: SemiPlanarFormat,
        visible: &OwnedFrame,
        coded_size: (u32, u32),
        crop_origin: (u32, u32),
        padding_codes: [u16; 3],
        extra_stride: usize,
    ) -> Self {
        let (coded_width, coded_height) = coded_size;
        let (crop_left, crop_top) = crop_origin;
        let bpc = format.bytes_per_component();
        let (cw, ch) = SemiPlanarFormat::chroma_dimensions(coded_width, coded_height);
        let y_stride = (coded_width as usize) * bpc + extra_stride;
        let uv_stride = (cw as usize) * (2 * bpc) + extra_stride;
        let mut frame = Self {
            format,
            coded_width,
            coded_height,
            crop: CropRect {
                left: crop_left,
                top: crop_top,
                width: visible.width,
                height: visible.height,
            },
            y_buf: vec![0_u8; y_stride * (coded_height as usize)],
            y_stride,
            uv_buf: vec![0_u8; uv_stride * (ch as usize)],
            uv_stride,
            sample_aspect: visible.sample_aspect,
            colour: visible.colour,
            hdr: visible.hdr,
        };
        for y in 0..coded_height {
            for x in 0..coded_width {
                frame.set_y(x, y, padding_codes[0]);
            }
        }
        for cy in 0..ch {
            for cx in 0..cw {
                frame.set_uv(cx, cy, padding_codes[1], padding_codes[2]);
            }
        }
        let bits = format.bit_depth();
        for y in 0..visible.height {
            for x in 0..visible.width {
                let code = read_owned_code(visible, 0, bits, x, y);
                frame.set_y(crop_left + x, crop_top + y, code);
            }
        }
        let (vcw, vch) = SemiPlanarFormat::chroma_dimensions(visible.width, visible.height);
        let c_left = crop_left / 2;
        let c_top = crop_top / 2;
        for cy in 0..vch {
            for cx in 0..vcw {
                let cb = read_owned_code(visible, 1, bits, cx, cy);
                let cr = read_owned_code(visible, 2, bits, cx, cy);
                frame.set_uv(c_left + cx, c_top + cy, cb, cr);
            }
        }
        frame
    }

    /// Writes one luma code (`[0, 255]` for `Nv12`, `[0, 1023]` shifted left by 6 for `P010`) at `(x, y)`.
    pub(crate) fn set_y(&mut self, x: u32, y: u32, code: u16) {
        let row = y as usize * self.y_stride;
        match self.format {
            SemiPlanarFormat::Nv12 => {
                self.y_buf[row + x as usize] = u8::try_from(code).unwrap();
            }
            SemiPlanarFormat::P010 => {
                let off = row + x as usize * 2;
                let shifted = code << 6;
                self.y_buf[off..off + 2].copy_from_slice(&shifted.to_le_bytes());
            }
        }
    }

    /// Writes one interleaved `(Cb, Cr)` pair at chroma coordinate `(cx, cy)`.
    pub(crate) fn set_uv(&mut self, cx: u32, cy: u32, cb: u16, cr: u16) {
        let row = cy as usize * self.uv_stride;
        match self.format {
            SemiPlanarFormat::Nv12 => {
                let off = row + cx as usize * 2;
                self.uv_buf[off] = u8::try_from(cb).unwrap();
                self.uv_buf[off + 1] = u8::try_from(cr).unwrap();
            }
            SemiPlanarFormat::P010 => {
                let off = row + cx as usize * 4;
                self.uv_buf[off..off + 2].copy_from_slice(&(cb << 6).to_le_bytes());
                self.uv_buf[off + 2..off + 4].copy_from_slice(&(cr << 6).to_le_bytes());
            }
        }
    }

    /// Borrows this owned semi-planar frame as a [`SemiPlanarFrame`].
    pub(crate) fn as_semi_planar(&self) -> SemiPlanarFrame<'_> {
        SemiPlanarFrame {
            format: self.format,
            coded_width: self.coded_width,
            coded_height: self.coded_height,
            crop: self.crop,
            y_plane: Plane {
                data: &self.y_buf,
                stride: self.y_stride,
            },
            uv_plane: Plane {
                data: &self.uv_buf,
                stride: self.uv_stride,
            },
            sample_aspect: self.sample_aspect,
            colour: self.colour,
            hdr: self.hdr,
        }
    }
}

fn read_owned_code(frame: &OwnedFrame, plane: usize, bits: u32, x: u32, y: u32) -> u16 {
    let row = y as usize * frame.strides[plane];
    if bits == 8 {
        u16::from(frame.buffers[plane][row + x as usize])
    } else {
        let off = row + x as usize * 2;
        u16::from_le_bytes([frame.buffers[plane][off], frame.buffers[plane][off + 1]])
    }
}

/// Helper to build a linear-transfer, BT.709-primaries colour description for a matrix and range.
pub(crate) fn linear_bt709_colour(matrix: Matrix, full_range: bool) -> ColourDescription {
    ColourDescription {
        matrix: match matrix {
            Matrix::Bt601 => ColourMatrix::Bt601,
            Matrix::Bt709 => ColourMatrix::Bt709,
            Matrix::Bt2020 => ColourMatrix::Bt2020Ncl,
        },
        range: if full_range {
            ColourRange::Full
        } else {
            ColourRange::Limited
        },
        primaries: koma_core::ColourPrimaries::Bt709,
        transfer: ColourTransfer::Linear,
        chroma: koma_core::ChromaLocation::Left,
    }
}

/// Asserts that `actual` and `expected` agree within `tolerance` on every channel.
pub(crate) fn assert_pixel_near(actual: [f32; 4], expected: [f64; 4], tolerance: f64, label: &str) {
    for c in 0..4 {
        let gpu = actual[c];
        let cpu = expected[c];
        let diff = (f64::from(gpu) - cpu).abs();
        assert!(
            diff <= tolerance,
            "{label} ch {c}: gpu {gpu} vs ref {cpu} (diff {diff:.6} > {tolerance:.6})"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;

    #[test]
    fn f16_decoder_handles_zero_subnormals_normals_and_specials() {
        assert_eq!(f16_to_f32(0x0000).to_bits(), 0.0_f32.to_bits());
        assert_eq!(f16_to_f32(0x8000).to_bits(), (-0.0_f32).to_bits());
        assert_eq!(f16_to_f32(0x0001).to_bits(), 2.0_f32.powi(-24).to_bits());
        assert_eq!(f16_to_f32(0x8001).to_bits(), (-2.0_f32.powi(-24)).to_bits());
        assert_eq!(f16_to_f32(0x3C00).to_bits(), 1.0_f32.to_bits());
        assert_eq!(f16_to_f32(0xBC00).to_bits(), (-1.0_f32).to_bits());
        assert!(f16_to_f32(0x7C00).is_infinite());
        assert!(f16_to_f32(0x7E00).is_nan());
    }

    /// A canvas of `width` pixels per row holding `pixels`, with no content box: the reference reads every pixel.
    fn canvas(pixels: &[[u8; 4]], width: u32) -> SubtitleImage<'_> {
        SubtitleImage {
            pixels: pixels.as_flattened(),
            width,
            height: u32::try_from(pixels.len()).unwrap() / width,
            content: None,
        }
    }

    /// `canvas` blended over a `target` picture that is `under` everywhere.
    fn blended(under: f64, target: (u32, u32), canvas: &SubtitleImage<'_>) -> Vec<[f64; 3]> {
        let mut scaled = vec![[under; 3]; (target.0 * target.1) as usize];
        blend_subtitles(&mut scaled, target, canvas);
        scaled
    }

    fn assert_light(actual: &[[f64; 3]], expected: &[[f64; 3]]) {
        assert_eq!(actual.len(), expected.len());
        for (index, (got, want)) in actual.iter().zip(expected).enumerate() {
            for c in 0..3 {
                assert!(
                    (got[c] - want[c]).abs() <= 1e-9,
                    "px {index} ch {c}: {} instead of {}",
                    got[c],
                    want[c]
                );
            }
        }
    }

    #[test]
    fn reference_blends_in_linear_light() {
        for (pixel, expected) in [
            ([255, 255, 255, 255], 1.0),
            ([0, 0, 0, 0], 0.25),
            ([0, 0, 0, 51], 0.2),
            ([128, 128, 128, 128], 128.0 / 255.0 + 0.25 * 127.0 / 255.0),
        ] {
            let got = blended(0.25, (1, 1), &canvas(&[pixel], 1));
            assert_light(&got, &[[expected; 3]]);
        }
    }

    #[test]
    fn reference_unpremultiplies_before_decoding() {
        let got = blended(0.0, (1, 1), &canvas(&[[64, 0, 0, 128]], 1));
        let red = transfer::to_linear(Transfer::Srgb, 0.5) * 128.0 / 255.0;
        assert_light(&got, &[[red, 0.0, 0.0]]);
        // A colour above its alpha is clamped to full.
        let got = blended(0.0, (1, 1), &canvas(&[[255, 0, 0, 128]], 1));
        assert_light(&got, &[[128.0 / 255.0, 0.0, 0.0]]);
    }

    #[test]
    fn reference_stretches_between_pixels() {
        let pixels = [[0; 4], [255; 4]];
        let expected = [0.0, 0.25, 0.75, 1.0].map(|v| [v; 3]);
        // Across a 2 × 1 canvas, then down a 1 × 2 one.
        assert_light(&blended(0.0, (4, 1), &canvas(&pixels, 2)), &expected);
        assert_light(&blended(0.0, (1, 4), &canvas(&pixels, 1)), &expected);
    }

    #[test]
    fn reference_mixes_samples_before_decoding_them() {
        let (black, white) = ([0, 0, 0, 255], [255; 4]);
        let decoded = |v| [transfer::to_linear(Transfer::Srgb, v); 3];
        let across = blended(0.0, (4, 1), &canvas(&[black, white], 2));
        assert_light(&across, &[0.0, 0.25, 0.75, 1.0].map(decoded));
        // Only the fourth tap is white: (1, 1) takes a sixteenth of it and (2, 2) nine sixteenths.
        let square = blended(0.0, (4, 4), &canvas(&[black, black, black, white], 2));
        assert_light(
            &[square[5], square[10]],
            &[1.0 / 16.0, 9.0 / 16.0].map(decoded),
        );
    }

    #[test]
    fn reference_with_a_clear_canvas_is_the_reference() {
        let colour = linear_bt709_colour(Matrix::Bt709, true);
        let mut frame = OwnedFrame::new(PixelFormat::Yuv420p, 4, 4, colour, 0);
        frame.fill_plane(0, 180);
        frame.fill_plane(1, 100);
        frame.fill_plane(2, 160);
        let source = frame.as_source();
        let output = Output::new(Scaler::Bilinear, Encoding::Srgb8);
        let target = (6, 4);
        let under = |pixel| {
            let pixels = [pixel; 24];
            reference_with_subtitles(&source, target, output, &canvas(&pixels, 6))
        };
        assert_eq!(under([0; 4]), reference(&source, target, output));
        assert_eq!(under([0, 0, 0, 255]), vec![[0, 0, 0, 255]; 24]);
    }

    #[test]
    fn block_on_parks_until_woken() {
        struct YieldOnce(bool);
        impl Future for YieldOnce {
            type Output = u32;
            fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
                if self.0 {
                    Poll::Ready(42)
                } else {
                    self.0 = true;
                    cx.waker().wake_by_ref();
                    Poll::Pending
                }
            }
        }
        assert_eq!(block_on(YieldOnce(false)), 42);
    }
}
