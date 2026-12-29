//! Upload memory for pictures: a worker fills a mapped buffer, and the UI thread only records its copy into the
//! texture (step 11 design, section 4.4).
#![forbid(unsafe_code)]

use crate::frame::RenderError;

/// A picture in upload memory with the texture it goes to.
pub struct StagedPicture {
    buffer: wgpu::Buffer,
    texture: wgpu::Texture,
    stride: u32,
}

impl StagedPicture {
    /// Copies straight-alpha RGBA rows into a new mapped buffer and creates the texture for them. This is the slow part:
    /// call it on a worker.
    ///
    /// # Panics
    /// When the device is out of memory for the buffer or the texture: wgpu hands that to the device's error handler,
    /// and its default one panics. The caller catches it on its worker.
    ///
    /// # Errors
    /// - [`RenderError::Picture`] when a side is zero or above the device's texture limit, `rgba` is not
    ///   `width * height * 4` bytes long, or the padded rows are above the device's buffer limit.
    /// - [`RenderError::StagingFull`] when the buffer cannot be mapped, which is so when the device is lost.
    pub fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<Self, RenderError> {
        // Checked before anything is created: wgpu reports such errors to its global handler, not to the caller.
        let limits = device.limits();
        let stride = row_stride(
            width,
            height,
            rgba.len(),
            limits.max_texture_dimension_2d,
            limits.max_buffer_size,
        )?;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("koma picture staging"),
            size: u64::from(stride) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        });
        fill(&buffer, rgba, width as usize * 4, stride as usize)?;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("koma picture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            // Slint takes a texture that can be bound and drawn into. `COPY_SRC` is for reading it back.
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Ok(Self {
            buffer,
            texture,
            stride,
        })
    }

    /// Records the copy. The texture may be drawn by what is submitted after the encoder.
    ///
    /// Also gives back the buffer that is copied from. wgpu keeps it alive as long as the copy needs it, so dropping it
    /// is always right, but whoever holds it last frees it. Keep it until the GPU is done and drop it away from the UI
    /// thread, as the textures that are retired: freeing is what an upload costs there (see the crate README).
    pub fn record(self, encoder: &mut wgpu::CommandEncoder) -> (wgpu::Texture, wgpu::Buffer) {
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.stride),
                    rows_per_image: Some(self.texture.height()),
                },
            },
            self.texture.as_image_copy(),
            self.texture.size(),
        );
        (self.texture, self.buffer)
    }
}

/// The bytes of a row in the buffer, when a picture of `width` × `height` in `bytes` fits the device: no side above
/// `max_side` and no buffer above `max_buffer`.
fn row_stride(
    width: u32,
    height: u32,
    bytes: usize,
    max_side: u32,
    max_buffer: u64,
) -> Result<u32, RenderError> {
    if width == 0 || height == 0 || width > max_side || height > max_side {
        return Err(RenderError::Picture);
    }
    if bytes as u64 != u64::from(width) * u64::from(height) * 4 {
        return Err(RenderError::Picture);
    }
    let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    if u64::from(stride) * u64::from(height) > max_buffer {
        return Err(RenderError::Picture);
    }
    Ok(stride)
}

/// Copies rows of `row` bytes into the mapped `buffer`, whose rows are `stride` bytes, and unmaps it.
fn fill(buffer: &wgpu::Buffer, rgba: &[u8], row: usize, stride: usize) -> Result<(), RenderError> {
    {
        let mut mapped = buffer
            .slice(..)
            .get_mapped_range_mut()
            .map_err(|_| RenderError::StagingFull)?;
        for (index, line) in rgba.chunks_exact(row).enumerate() {
            let to = index * stride;
            mapped.slice(to..to + row).copy_from_slice(line);
        }
    }
    buffer.unmap();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testing::{block_on, device, read_rgba8, shared_gpu};

    /// Pixels of which no two neighbours and no two channels are alike, alpha among them.
    fn pixels(width: u32, height: u32) -> Vec<u8> {
        (0..width * height * 4)
            .map(|index| u8::try_from((index * 7 + index / 4 * 3 + 11) % 251).unwrap())
            .collect()
    }

    #[test]
    fn the_buffer_comes_back_to_be_freed() {
        let (device, _) = device();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let (texture, buffer) = staged(65, 3, &pixels(65, 3)).record(&mut encoder);
        // The one that was copied from, with its rows padded to 512 bytes.
        assert_eq!((texture.width(), buffer.size()), (65, 512 * 3));
    }

    fn upload(pictures: Vec<StagedPicture>) -> Vec<wgpu::Texture> {
        let (device, queue) = device();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let textures = pictures
            .into_iter()
            .map(|picture| picture.record(&mut encoder).0)
            .collect();
        queue.submit([encoder.finish()]);
        textures
    }

    fn assert_holds(texture: &wgpu::Texture, width: u32, height: u32, rgba: &[u8]) {
        let (device, queue) = device();
        assert_eq!((texture.width(), texture.height()), (width, height));
        let read = read_rgba8(device, queue, texture);
        assert_eq!(read.as_flattened(), rgba, "{width} x {height}");
    }

    fn staged(width: u32, height: u32, rgba: &[u8]) -> StagedPicture {
        StagedPicture::new(&device().0, width, height, rgba).expect("a staged picture")
    }

    #[test]
    fn pixels_arrive_unchanged() {
        // Rows that are padded, filled exactly and one pixel over.
        for width in [1, 63, 64, 65] {
            let rgba = pixels(width, 3);
            let textures = upload(vec![staged(width, 3, &rgba)]);
            assert_holds(&textures[0], width, 3, &rgba);
        }
    }

    #[test]
    fn one_pixel_works() {
        let rgba = [200, 90, 30, 128];
        let textures = upload(vec![staged(1, 1, &rgba)]);
        assert_holds(&textures[0], 1, 1, &rgba);
    }

    #[test]
    fn two_pictures_in_one_encoder() {
        let (small, large) = (pixels(5, 9), pixels(70, 2));
        let textures = upload(vec![staged(5, 9, &small), staged(70, 2, &large)]);
        assert_holds(&textures[0], 5, 9, &small);
        assert_holds(&textures[1], 70, 2, &large);
    }

    #[test]
    fn the_texture_has_the_agreed_format() {
        let texture = upload(vec![staged(3, 2, &pixels(3, 2))]).remove(0);
        assert_eq!(texture.format(), wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(texture.mip_level_count(), 1);
        assert_eq!(
            texture.usage(),
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC
        );
    }

    #[test]
    fn wrong_sizes_are_refused() {
        let device = &device().0;
        let side = device.limits().max_texture_dimension_2d;
        let long = vec![0; (side as usize + 1) * 4];
        let bytes = pixels(4, 2);
        for (width, height, rgba) in [
            (0, 2, &bytes[..0]),
            (4, 0, &bytes[..0]),
            (4, 2, &bytes[1..]),
            (4, 2, &long[..33]),
            (side + 1, 1, &long[..]),
            (1, side + 1, &long[..]),
        ] {
            let bytes = rgba.len();
            assert_eq!(
                StagedPicture::new(device, width, height, rgba).err(),
                Some(RenderError::Picture),
                "{width} x {height}, {bytes} bytes"
            );
        }
        // Exactly at the limit of the device, on each side.
        for (width, height) in [(side, 1), (1, side)] {
            assert!(StagedPicture::new(device, width, height, &long[4..]).is_ok());
        }
    }

    #[test]
    fn a_lost_device_is_refused() {
        // A second device of the same adapter, so that the shared one lives on.
        let descriptor = wgpu::DeviceDescriptor::default();
        let (device, _queue) =
            block_on(shared_gpu().adapter.request_device(&descriptor)).expect("a second device");
        device.destroy();
        assert_eq!(
            StagedPicture::new(&device, 1, 1, &[1, 2, 3, 4]).err(),
            Some(RenderError::StagingFull)
        );
    }

    #[test]
    fn a_picture_above_the_buffer_limit_is_refused() {
        // 65 pixels take two times 256 bytes a row.
        assert_eq!(row_stride(65, 3, 65 * 3 * 4, 4096, 1536), Ok(512));
        assert_eq!(
            row_stride(65, 3, 65 * 3 * 4, 4096, 1535),
            Err(RenderError::Picture)
        );
    }

    #[test]
    fn memory_that_is_not_mapped_is_refused() {
        // A lost device gives such buffers: none it creates can be mapped.
        let buffer = device().0.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test unmapped"),
            size: 256,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        assert_eq!(
            fill(&buffer, &[1, 2, 3, 4], 4, 256),
            Err(RenderError::StagingFull)
        );
    }
}
