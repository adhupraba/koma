//! Pre-allocated ring of mapped GPU staging buffers so frame copies run on the video thread instead of the UI thread
//! (step 5 design, section 5.5).

use std::sync::{Arc, Mutex};

use koma_core::PixelFormat;

use crate::colour::Transfer;
use crate::frame::{RenderError, SourceFrame};
use crate::renderer::pack_convert_uniforms;
use crate::textures::PlaneFormat;
use crate::uniforms::CONVERT_SIZE;

/// Minimum inter-plane offset alignment (`D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT` = 512 bytes)
/// so `copy_buffer_to_texture` avoids an extra copy on DX12 while satisfying Vulkan and Metal.
const PLANE_OFFSET_ALIGNMENT: usize = 512;

struct StagingLayout {
    row_bytes: [usize; 3],
    padded_strides: [u32; 3],
    offsets: [usize; 3],
    total_size: u64,
}

fn compute_staging_layout(
    plane_sizes: [(u32, u32); 3],
    sample_bytes: usize,
) -> Option<StagingLayout> {
    let row_align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
    let plane_align = PLANE_OFFSET_ALIGNMENT.max(row_align);
    let mut row_bytes = [0_usize; 3];
    let mut padded_strides = [0_u32; 3];
    let mut offsets = [0_usize; 3];
    let mut cursor = 0_usize;
    for i in 0..3 {
        let (w, h) = plane_sizes[i];
        let rb = (w as usize).checked_mul(sample_bytes);
        let padded = rb.and_then(|b| b.div_ceil(row_align).checked_mul(row_align));
        let stride = padded.and_then(|p| u32::try_from(p).ok());
        let aligned = cursor.div_ceil(plane_align).checked_mul(plane_align);
        let next = padded
            .and_then(|p| p.checked_mul(h as usize))
            .and_then(|bytes| aligned.and_then(|off| off.checked_add(bytes)));
        let (Some(rb), Some(stride), Some(off), Some(next_cursor)) = (rb, stride, aligned, next)
        else {
            return None;
        };
        row_bytes[i] = rb;
        padded_strides[i] = stride;
        offsets[i] = off;
        cursor = next_cursor;
    }
    u64::try_from(cursor).ok().map(|total_size| StagingLayout {
        row_bytes,
        padded_strides,
        offsets,
        total_size,
    })
}

/// A ring of pre-mapped upload buffers for frames of one format and size.
pub struct Staging {
    format: PixelFormat,
    info: PlaneFormat,
    width: u32,
    height: u32,
    plane_sizes: [(u32, u32); 3],
    row_bytes: [usize; 3],
    padded_strides: [u32; 3],
    offsets: [usize; 3],
    pool: Arc<Mutex<Vec<wgpu::Buffer>>>,
}

/// One filled staging buffer ready to be copied into [`crate::Renderer`]'s plane textures.
pub struct Slot {
    pub(crate) buffer: Option<wgpu::Buffer>,
    pub(crate) pool: Arc<Mutex<Vec<wgpu::Buffer>>>,
    pub(crate) meta: SlotMeta,
}

#[derive(Clone, Copy)]
pub(crate) struct SlotMeta {
    pub(crate) format: PixelFormat,
    pub(crate) info: PlaneFormat,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) sample_aspect: (u32, u32),
    pub(crate) plane_sizes: [(u32, u32); 3],
    pub(crate) padded_strides: [u32; 3],
    pub(crate) offsets: [usize; 3],
    pub(crate) uniforms: [u8; CONVERT_SIZE],
    /// The frame's transfer, so the draw can rewrite the tone curve.
    pub(crate) transfer: Transfer,
    /// The source peak the frame's metadata states, in cd/m².
    pub(crate) static_peak: f64,
}

impl Staging {
    /// Allocates `slots` mapped staging buffers for frames of `(format, width, height)`.
    ///
    /// # Errors
    /// Returns [`RenderError::UnsupportedFormat`] for unsupported formats, [`RenderError::PlaneMismatch`] for zero
    /// or overflowing dimensions, or [`RenderError::StagingFull`] when `slots` is zero.
    pub fn new(
        device: &wgpu::Device,
        format: PixelFormat,
        width: u32,
        height: u32,
        slots: usize,
    ) -> Result<Self, RenderError> {
        let info = PlaneFormat::from_pixel_format(format).ok_or(RenderError::UnsupportedFormat)?;
        if width == 0 || height == 0 {
            return Err(RenderError::PlaneMismatch { plane: 0 });
        }
        if slots == 0 {
            return Err(RenderError::StagingFull);
        }
        let chroma = info.chroma_size(width, height);
        let plane_sizes = [(width, height), chroma, chroma];
        let layout = compute_staging_layout(plane_sizes, info.bytes_per_sample())
            .ok_or(RenderError::PlaneMismatch { plane: 0 })?;

        let mut buffers = Vec::with_capacity(slots);
        for _ in 0..slots {
            buffers.push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("koma staging slot"),
                size: layout.total_size,
                usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            }));
        }

        Ok(Self {
            format,
            info,
            width,
            height,
            plane_sizes,
            row_bytes: layout.row_bytes,
            padded_strides: layout.padded_strides,
            offsets: layout.offsets,
            pool: Arc::new(Mutex::new(buffers)),
        })
    }

    /// The pixel format this ring accepts.
    #[must_use]
    pub const fn format(&self) -> PixelFormat {
        self.format
    }

    /// The luma dimensions `(width, height)` this ring accepts.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Copies `frame`'s planes into a free mapped buffer from the ring, unmaps it, and returns the [`Slot`].
    ///
    /// # Errors
    /// Returns [`RenderError::StagingFull`] when every slot is in use (without allocating), or
    /// [`RenderError::UnsupportedFormat`] / [`RenderError::PlaneMismatch`] when `frame` is invalid or does not match
    /// this ring's format and size.
    pub fn write(&self, frame: &SourceFrame<'_>) -> Result<Slot, RenderError> {
        if frame.format != self.format {
            return Err(RenderError::UnsupportedFormat);
        }
        if frame.width != self.width || frame.height != self.height {
            return Err(RenderError::PlaneMismatch { plane: 0 });
        }
        frame.check()?;

        let buffer = pop_slot(&self.pool).ok_or(RenderError::StagingFull)?;
        copy_planes_into_mapped(
            &buffer,
            frame,
            self.plane_sizes,
            self.row_bytes,
            self.padded_strides,
            self.offsets,
        );
        buffer.unmap();

        let (uniforms, tone) = pack_convert_uniforms(frame, self.info);
        Ok(Slot {
            buffer: Some(buffer),
            pool: Arc::clone(&self.pool),
            meta: SlotMeta {
                format: self.format,
                info: self.info,
                width: self.width,
                height: self.height,
                sample_aspect: frame.sample_aspect,
                plane_sizes: self.plane_sizes,
                padded_strides: self.padded_strides,
                offsets: self.offsets,
                uniforms,
                transfer: tone.transfer,
                static_peak: tone.static_peak,
            },
        })
    }
}

fn pop_slot(pool: &Mutex<Vec<wgpu::Buffer>>) -> Option<wgpu::Buffer> {
    #[allow(clippy::expect_used)] // invariant: staging pool mutex is never poisoned
    pool.lock()
        .expect("invariant: staging pool mutex is not poisoned")
        .pop()
}

fn copy_planes_into_mapped(
    buffer: &wgpu::Buffer,
    frame: &SourceFrame<'_>,
    plane_sizes: [(u32, u32); 3],
    row_bytes: [usize; 3],
    padded_strides: [u32; 3],
    offsets: [usize; 3],
) {
    #[allow(clippy::expect_used)] // invariant: buffers in the free pool are mapped for writing
    let mut mapped = buffer
        .slice(..)
        .get_mapped_range_mut()
        .expect("invariant: free staging buffer is mapped");
    for (index, plane) in frame.planes.iter().enumerate() {
        let rows = plane_sizes[index].1 as usize;
        let width_bytes = row_bytes[index];
        let dst_stride = padded_strides[index] as usize;
        let dst_base = offsets[index];
        for row in 0..rows {
            let src_start = row * plane.stride;
            let dst_start = dst_base + row * dst_stride;
            mapped
                .slice(dst_start..dst_start + width_bytes)
                .copy_from_slice(&plane.data[src_start..src_start + width_bytes]);
        }
    }
}

pub(crate) fn return_slot(pool: &Mutex<Vec<wgpu::Buffer>>, buffer: wgpu::Buffer, ok: bool) {
    if ok {
        #[allow(clippy::expect_used)] // invariant: staging pool mutex is never poisoned
        pool.lock()
            .expect("invariant: staging pool mutex is not poisoned")
            .push(buffer);
    }
}

impl Slot {
    pub(crate) fn into_parts(mut self) -> (wgpu::Buffer, Arc<Mutex<Vec<wgpu::Buffer>>>, SlotMeta) {
        #[allow(clippy::expect_used)]
        // invariant: Slot owns its buffer until consumed by upload_staged or Drop
        let buffer = self.buffer.take().expect("invariant: slot holds buffer");
        let pool = Arc::clone(&self.pool);
        (buffer, pool, self.meta)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(buffer) = self.buffer.take() {
            let pool = Arc::clone(&self.pool);
            let returned = buffer.clone();
            buffer.map_async(wgpu::MapMode::Write, .., move |result| {
                return_slot(&pool, returned, result.is_ok());
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use koma_core::{
        ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries, ColourRange,
        ColourTransfer, ContentLight, HdrMetadata,
    };

    use crate::colour::Matrix;
    use crate::renderer::{Encoding, Output, Renderer, Scaler};
    use crate::testing::{
        OwnedFrame, device, linear_bt709_colour, make_rgba8_target, read_rgba8, render_on,
        rgb_to_yuv_codes,
    };

    fn render_staged_on(
        renderer: &mut Renderer,
        staging: &Staging,
        frame: &SourceFrame<'_>,
        target_size: (u32, u32),
        output: Output,
    ) -> Vec<[u8; 4]> {
        let (device, queue) = device();
        let slot = staging.write(frame).expect("staging write failed");
        let target = make_rgba8_target(device, target_size.0, target_size.1);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.upload_staged(device, queue, &mut encoder, slot);
        renderer
            .draw(device, &mut encoder, &target, output)
            .expect("draw after upload_staged failed");
        queue.submit([encoder.finish()]);
        read_rgba8(device, queue, &target)
    }

    fn assert_validation_and_ring_capacity(device: &wgpu::Device) -> Staging {
        assert_eq!(
            Staging::new(device, PixelFormat::Other, 16, 16, 2).err(),
            Some(RenderError::UnsupportedFormat)
        );
        assert_eq!(
            Staging::new(device, PixelFormat::Yuv420p, 0, 16, 2).err(),
            Some(RenderError::PlaneMismatch { plane: 0 })
        );
        assert_eq!(
            Staging::new(device, PixelFormat::Yuv420p, 16, 0, 2).err(),
            Some(RenderError::PlaneMismatch { plane: 0 })
        );
        assert_eq!(
            Staging::new(device, PixelFormat::Yuv420p, 16, 16, 0).err(),
            Some(RenderError::StagingFull)
        );
        assert_eq!(
            Staging::new(device, PixelFormat::Yuv420p, u32::MAX, 1, 1).err(),
            Some(RenderError::PlaneMismatch { plane: 0 })
        );
        assert_eq!(
            Staging::new(device, PixelFormat::Yuv444p10, 1 << 30, u32::MAX, 1).err(),
            Some(RenderError::PlaneMismatch { plane: 0 })
        );

        let one_row = Staging::new(device, PixelFormat::Yuv420p, 16, 1, 1).unwrap();
        assert_eq!(one_row.padded_strides, [256, 256, 256]);
        assert_eq!(
            one_row.offsets,
            [0, 512, 1024],
            "inter-plane offsets must satisfy 512-byte DX12 placement alignment"
        );

        let staging = Staging::new(device, PixelFormat::Yuv420p, 16, 16, 2).unwrap();
        assert_eq!(staging.format(), PixelFormat::Yuv420p);
        assert_eq!(staging.size(), (16, 16));

        let colour = linear_bt709_colour(Matrix::Bt709, true);
        let mut frame = OwnedFrame::new(PixelFormat::Yuv420p, 16, 16, colour, 16);
        let red = rgb_to_yuv_codes([0.9, 0.2, 0.1], Matrix::Bt709, true, 8);
        for (p, code) in red.into_iter().enumerate() {
            frame.fill_plane(p, code);
        }

        let mut wrong_fmt = OwnedFrame::new(PixelFormat::Yuv422p, 16, 16, colour, 0);
        wrong_fmt.fill_plane(0, 128);
        assert_eq!(
            staging.write(&wrong_fmt.as_source()).err(),
            Some(RenderError::UnsupportedFormat)
        );
        let mut wrong_size = OwnedFrame::new(PixelFormat::Yuv420p, 32, 16, colour, 0);
        wrong_size.fill_plane(0, 128);
        assert_eq!(
            staging.write(&wrong_size.as_source()).err(),
            Some(RenderError::PlaneMismatch { plane: 0 })
        );
        let mut wrong_height = OwnedFrame::new(PixelFormat::Yuv420p, 16, 32, colour, 0);
        wrong_height.fill_plane(0, 128);
        assert_eq!(
            staging.write(&wrong_height.as_source()).err(),
            Some(RenderError::PlaneMismatch { plane: 0 })
        );
        let mut broken = frame.as_source();
        broken.planes[2].data = &[];
        assert_eq!(
            staging.write(&broken).err(),
            Some(RenderError::PlaneMismatch { plane: 2 })
        );

        let slot1 = staging.write(&frame.as_source()).unwrap();
        let slot2 = staging.write(&frame.as_source()).unwrap();
        assert_eq!(
            staging.write(&frame.as_source()).err(),
            Some(RenderError::StagingFull)
        );

        drop(slot1);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let slot3 = staging.write(&frame.as_source()).unwrap();
        drop(slot2);
        drop(slot3);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();

        let pool = Mutex::new(Vec::new());
        let dummy_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test error return"),
            size: 256,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        return_slot(&pool, dummy_buf, false);
        assert!(pool.lock().unwrap().is_empty());

        staging
    }

    fn assert_pixel_parity(device: &wgpu::Device, staging: &Staging) {
        let mut direct_renderer = Renderer::new(device);
        let mut staged_renderer = Renderer::new(device);
        let output = Output::new(Scaler::Bicubic, Encoding::Srgb8);
        let colour = linear_bt709_colour(Matrix::Bt709, true);
        let mut frame = OwnedFrame::new(PixelFormat::Yuv420p, 16, 16, colour, 16);

        for step in 0..6_u32 {
            let v = f64::from(step + 1) / 7.0;
            let codes = rgb_to_yuv_codes([v, 1.0 - v, 0.5], Matrix::Bt709, true, 8);
            for (p, code) in codes.into_iter().enumerate() {
                frame.fill_plane(p, code);
            }
            let src = frame.as_source();
            let direct = render_on(&mut direct_renderer, &src, (24, 24), output);
            let staged = render_staged_on(&mut staged_renderer, staging, &src, (24, 24), output);
            assert_eq!(staged, direct, "8-bit step {step} staged != direct");
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        }

        let hdr_colour = ColourDescription {
            matrix: ColourMatrix::Bt2020Ncl,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt2020,
            transfer: ColourTransfer::Pq,
            chroma: ChromaLocation::TopLeft,
        };
        let mut hdr = OwnedFrame::new(PixelFormat::Yuv420p10, 64, 32, hdr_colour, 24);
        hdr.hdr = HdrMetadata {
            content_light: Some(ContentLight {
                max_cll: 1000,
                max_fall: 400,
            }),
            mastering: None,
        };
        for y in 0..32_u32 {
            for x in 0..64_u32 {
                hdr.set_sample(0, x, y, u16::try_from(64 + x * 10 + y * 6).unwrap());
            }
        }
        for y in 0..16_u32 {
            for x in 0..32_u32 {
                hdr.set_sample(1, x, y, u16::try_from(400 + y * 14).unwrap());
                hdr.set_sample(2, x, y, u16::try_from(700 - y * 14).unwrap());
            }
        }
        let hdr_staging = Staging::new(device, PixelFormat::Yuv420p10, 64, 32, 2).unwrap();
        let hdr_src = hdr.as_source();
        assert_eq!(
            render_staged_on(
                &mut staged_renderer,
                &hdr_staging,
                &hdr_src,
                (48, 32),
                output
            ),
            render_on(&mut direct_renderer, &hdr_src, (48, 32), output),
            "10-bit PQ HDR10 staged != direct"
        );

        let mut odd = OwnedFrame::new(PixelFormat::Yuv420p, 1919, 1079, colour, 13);
        let cyan = rgb_to_yuv_codes([0.2, 0.8, 0.8], Matrix::Bt709, true, 8);
        for (p, code) in cyan.into_iter().enumerate() {
            odd.fill_plane(p, code);
        }
        for y in 0..1079_u32 {
            let luma = u16::try_from(16 + (y * 219) / 1078).unwrap();
            for x in 0..1919_u32 {
                odd.set_sample(0, x, y, luma);
            }
        }
        let odd_staging = Staging::new(device, PixelFormat::Yuv420p, 1919, 1079, 1).unwrap();
        let odd_src = odd.as_source();
        assert_eq!(
            render_staged_on(
                &mut staged_renderer,
                &odd_staging,
                &odd_src,
                (320, 180),
                output
            ),
            render_on(&mut direct_renderer, &odd_src, (320, 180), output),
            "odd 1919x1079 staged != direct"
        );

        assert_trimmed_slice_parity(
            device,
            &mut direct_renderer,
            &mut staged_renderer,
            staging,
            &frame,
            output,
        );
    }

    fn assert_trimmed_slice_parity(
        device: &wgpu::Device,
        direct_renderer: &mut Renderer,
        staged_renderer: &mut Renderer,
        staging: &Staging,
        frame: &OwnedFrame,
        output: Output,
    ) {
        // FFmpeg slices end at (rows - 1) * stride + row_bytes without trailing padding on the last row.
        let mut trimmed_src = frame.as_source();
        for (i, plane) in trimmed_src.planes.iter_mut().enumerate() {
            let row_bytes = PixelFormat::Yuv420p.plane_row_bytes(i, 16).unwrap();
            let rows = PixelFormat::Yuv420p.plane_rows(i, 16).unwrap() as usize;
            let exact_len = (rows - 1) * plane.stride + row_bytes;
            plane.data = &plane.data[..exact_len];
        }
        assert_eq!(trimmed_src.check(), Ok(()));
        assert_eq!(
            render_staged_on(staged_renderer, staging, &trimmed_src, (24, 24), output),
            render_on(direct_renderer, &trimmed_src, (24, 24), output),
            "trimmed last-row slice staged != direct"
        );
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }

    #[test]
    fn staging_ring_limits_reclaim_validation_and_pixel_parity() {
        let (device, _) = device();
        let staging = assert_validation_and_ring_capacity(device);
        assert_pixel_parity(device, &staging);
    }
}
