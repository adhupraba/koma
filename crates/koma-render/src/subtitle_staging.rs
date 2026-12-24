//! Upload buffers for the subtitle canvas, so that the subtitle thread makes the copy and not the UI thread
//! (subtitle upload design, 2026-12-24).

use crate::frame::RenderError;
use crate::layout::Rect;
use crate::pool::{BufferPool, PooledBuffer};
use crate::subtitles::{SubtitleImage, with_border};

/// The buffers of a ring: two changes waiting, one being filled, one just taken and one in use by the GPU.
const RING_BUFFERS: usize = 5;

/// The smallest buffer, unless the whole canvas needs less: a line or two of text.
const MIN_BUFFER_SIZE: u64 = 1_048_576;

/// A ring of upload buffers for subtitle images, filled on the subtitle thread. The ring is made for the first image and
/// made anew, larger, for an image that does not fit.
pub struct SubtitleStaging {
    device: wgpu::Device,
    max_side: u32,
    max_buffer_size: u64,
    ring: Option<Ring>,
}

/// The buffers and the size of each.
struct Ring {
    pool: BufferPool,
    size: u64,
}

/// One staged subtitle image, for [`crate::Renderer::set_subtitles_staged`]. Dropping it instead returns its buffer.
pub struct SubtitleSlot {
    pub(crate) buffer: PooledBuffer,
    /// The size of the whole canvas.
    pub(crate) canvas: (u32, u32),
    /// The box holding every non-zero pixel.
    pub(crate) content: Rect,
    /// The box the buffer holds: the content and its border.
    pub(crate) upload: Rect,
    /// The bytes of a row in the buffer.
    pub(crate) stride: u32,
}

/// The bytes of a row of `width` pixels in a buffer, as a copy to a texture needs it.
fn stride(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

/// The bytes of a box in a buffer.
fn box_size(width: u32, height: u32) -> u64 {
    u64::from(stride(width)) * u64::from(height)
}

/// The size of a new ring's buffers for a box of `needed` bytes on a canvas of `canvas` bytes: with room to grow where the
/// device's `limit` allows it, and `None` when the box itself is above the limit.
fn buffer_size(needed: u64, canvas: u64, limit: u64) -> Option<u64> {
    let roomy = needed.next_power_of_two().max(MIN_BUFFER_SIZE).min(canvas);
    [roomy, needed].into_iter().find(|&size| size <= limit)
}

impl SubtitleStaging {
    /// A ring on `device`, the one of the [`crate::Renderer`] that gets the slots. Allocates no buffer yet.
    #[must_use]
    pub fn new(device: wgpu::Device) -> Self {
        let limits = device.limits();
        Self {
            device,
            max_side: limits.max_texture_dimension_2d,
            max_buffer_size: limits.max_buffer_size,
            ring: None,
        }
    }

    /// Copies the content box of `image` and a border of two pixels into a free buffer. This is the slow part of an
    /// upload, so call it on the subtitle thread.
    ///
    /// Allocates only for the first image and for one that does not fit the ring's buffers.
    ///
    /// # Errors
    /// - [`RenderError::SubtitleImage`] when [`crate::Renderer::set_subtitles`] would refuse `image`, or when it has no
    ///   content: there is nothing to stage then.
    /// - [`RenderError::StagingFull`] when every buffer is in use, the device is lost, or it allows no buffer that large. The
    ///   caller then gives the image to `set_subtitles`.
    pub fn write(&mut self, image: &SubtitleImage<'_>) -> Result<SubtitleSlot, RenderError> {
        image.check(self.max_side)?;
        let content = image.content.ok_or(RenderError::SubtitleImage)?;
        let canvas = (image.width, image.height);
        let upload = with_border(content, canvas);
        let needed = box_size(upload.width, upload.height);
        if self.ring.as_ref().is_none_or(|ring| ring.size < needed) {
            let size = buffer_size(needed, box_size(canvas.0, canvas.1), self.max_buffer_size)
                .ok_or(RenderError::StagingFull)?;
            let label = "koma subtitle staging";
            self.ring = Some(Ring {
                pool: BufferPool::new(&self.device, label, size, RING_BUFFERS),
                size,
            });
        }
        let stride = stride(upload.width);
        let fill = |mapped: &mut _| copy_box(image, upload, stride as usize, mapped);
        let buffer = self
            .ring
            .as_ref()
            .and_then(|ring| ring.pool.write(fill))
            .ok_or(RenderError::StagingFull)?;
        Ok(SubtitleSlot {
            buffer,
            canvas,
            content,
            upload,
            stride,
        })
    }
}

/// Copies the pixels of `area` from `image`, which holds it, into rows of `stride` bytes.
fn copy_box(
    image: &SubtitleImage<'_>,
    area: Rect,
    stride: usize,
    mapped: &mut wgpu::BufferViewMut,
) {
    let row_bytes = area.width as usize * 4;
    let rows = image
        .pixels
        .chunks_exact(image.width as usize * 4)
        .skip(area.y as usize)
        .take(area.height as usize);
    for (index, row) in rows.enumerate() {
        let from = area.x as usize * 4;
        let to = index * stride;
        mapped
            .slice(to..to + row_bytes)
            .copy_from_slice(&row[from..from + row_bytes]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testing::{device, renderer};

    /// The bytes of a `width` × `height` canvas whose pixels all differ.
    fn pixels(width: u32, height: u32) -> Vec<u8> {
        (0..width * height).flat_map(u32::to_le_bytes).collect()
    }

    fn image(pixels: &[u8], (width, height): (u32, u32), content: Rect) -> SubtitleImage<'_> {
        SubtitleImage {
            pixels,
            width,
            height,
            content: Some(content),
        }
    }

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn free(staging: &SubtitleStaging) -> usize {
        staging.ring.as_ref().expect("a ring").pool.free()
    }

    #[test]
    fn buffers_are_roomy_but_no_larger_than_the_canvas_or_the_limit() {
        const MIB: u64 = 1 << 20;
        for (needed, canvas, limit, expected) in [
            (256, 8 * MIB, 256 * MIB, Some(MIB)),
            (MIB, 8 * MIB, 256 * MIB, Some(MIB)),
            (MIB + 256, 8 * MIB, 256 * MIB, Some(2 * MIB)),
            (5 * MIB, 6 * MIB, 256 * MIB, Some(6 * MIB)),
            (256, 1024, 256 * MIB, Some(1024)),
            (5 * MIB, 9 * MIB, 8 * MIB, Some(8 * MIB)),
            (5 * MIB, 9 * MIB, 6 * MIB, Some(5 * MIB)),
            (5 * MIB, 9 * MIB, 5 * MIB, Some(5 * MIB)),
            (5 * MIB, 9 * MIB, 5 * MIB - 1, None),
        ] {
            assert_eq!(
                buffer_size(needed, canvas, limit),
                expected,
                "needed={needed} canvas={canvas} limit={limit}"
            );
        }
    }

    #[test]
    fn a_full_ring_refuses_until_a_buffer_comes_back() {
        let (device, queue) = device();
        let mut staging = SubtitleStaging::new(device.clone());
        assert!(staging.ring.is_none(), "nothing is allocated yet");
        let bytes = pixels(80, 6);
        let picture = image(&bytes, (80, 6), rect(4, 1, 66, 2));
        let mut slots: Vec<SubtitleSlot> = (0..RING_BUFFERS)
            .map(|_| staging.write(&picture).expect("a free buffer"))
            .collect();
        assert_eq!(slots[0].canvas, (80, 6));
        assert_eq!(slots[0].content, rect(4, 1, 66, 2));
        assert_eq!(slots[0].upload, rect(2, 0, 70, 5));
        assert_eq!(slots[0].stride, 512, "70 pixels, up to a multiple of 256");
        assert_eq!(
            staging.write(&picture).err(),
            Some(RenderError::StagingFull)
        );

        // A slot that is dropped gives its buffer back.
        slots.pop();
        staging.ring.as_ref().unwrap().pool.wait_for_free(device, 1);

        // So does one that was drawn, once its copy has run.
        let mut renderer = renderer();
        renderer.set_subtitles_staged(device, slots.pop().unwrap());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer.subtitles.copy_pending(&mut encoder);
        assert_eq!(free(&staging), 1);
        queue.submit([encoder.finish()]);
        staging.ring.as_ref().unwrap().pool.wait_for_free(device, 2);
        assert!(staging.write(&picture).is_ok());
    }

    #[test]
    fn the_ring_is_remade_only_for_a_box_that_does_not_fit() {
        let (device, _) = device();
        let mut staging = SubtitleStaging::new(device.clone());
        // One row of the small box and its border takes 256 bytes; the whole canvas takes 40 rows of 512.
        let bytes = pixels(100, 40);
        let size = |staging: &SubtitleStaging| staging.ring.as_ref().map(|ring| ring.size);
        let small_canvas = image(&bytes[..16 * 4 * 4], (16, 4), rect(0, 0, 16, 4));
        let small = staging.write(&small_canvas).unwrap();
        assert_eq!(size(&staging), Some(4 * 256));

        let full = image(&bytes, (100, 40), rect(0, 0, 100, 40));
        let large = staging.write(&full).unwrap();
        assert_eq!(size(&staging), Some(40 * 512));
        assert_eq!(free(&staging), RING_BUFFERS - 1);

        // Buffers of the old ring do not join the new one.
        drop(small);
        drop(large);
        staging
            .ring
            .as_ref()
            .unwrap()
            .pool
            .wait_for_free(device, RING_BUFFERS);
        let same_size = [(); 2].map(|()| staging.write(&full).unwrap());
        let smaller = staging.write(&small_canvas).unwrap();
        assert_eq!(size(&staging), Some(40 * 512), "all fit");
        assert_eq!(free(&staging), RING_BUFFERS - 3);
        drop((same_size, smaller));
    }

    #[test]
    fn images_that_cannot_be_staged_are_refused() {
        let (device, _) = device();
        let mut staging = SubtitleStaging::new(device.clone());
        let bytes = pixels(16, 4);
        let picture = image(&bytes, (16, 4), rect(0, 0, 16, 4));
        let nothing = SubtitleImage {
            content: None,
            ..picture
        };
        let short = SubtitleImage {
            pixels: &bytes[1..],
            ..picture
        };
        let side = device.limits().max_texture_dimension_2d + 1;
        let long = pixels(side, 1);
        let wide = image(&long, (side, 1), rect(0, 0, 1, 1));
        for refused in [nothing, short, wide] {
            assert_eq!(
                staging.write(&refused).err(),
                Some(RenderError::SubtitleImage)
            );
        }
        staging.max_buffer_size = 4 * 256 - 1;
        assert_eq!(
            staging.write(&picture).err(),
            Some(RenderError::StagingFull)
        );
        assert!(staging.ring.is_none(), "no refusal allocates");
        staging.max_buffer_size = 4 * 256;
        assert!(staging.write(&picture).is_ok());
    }
}
