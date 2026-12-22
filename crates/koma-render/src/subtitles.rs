//! The subtitle canvas the player hands over, and the texture the renderer keeps it in (step 6 design, section 6.6).

use crate::frame::RenderError;
use crate::layout::Rect;
use crate::textures::create_2d;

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

/// The canvas texture and what of it is shown.
pub(crate) struct SubtitleLayer {
    texture: Option<wgpu::Texture>,
    /// The box of the texture that may be non-zero; it stays while the subtitles are hidden.
    held: Option<Rect>,
    /// `held` while an image with content is set.
    shown: Option<Rect>,
}

impl SubtitleLayer {
    pub(crate) fn new(_device: &wgpu::Device) -> Self {
        Self {
            texture: None,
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
            .texture
            .as_ref()
            .is_some_and(|texture| (texture.width(), texture.height()) != size)
        {
            self.texture = None;
            self.held = None;
        }
        let texture = self
            .texture
            .get_or_insert_with(|| canvas_texture(device, size));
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
                ..texture.as_image_copy()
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

    /// The box of the shown content in canvas pixels; `None` when there is nothing to draw.
    #[cfg_attr(not(test), expect(dead_code, reason = "used from plan task 2"))]
    pub(crate) fn shown(&self) -> Option<Rect> {
        self.shown
    }

    #[cfg(test)]
    pub(crate) fn texture(&self) -> Option<&wgpu::Texture> {
        self.texture.as_ref()
    }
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

    use crate::renderer::Renderer;
    use crate::testing::{device, read_rgba8};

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
        let mut renderer = Renderer::new(device);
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
}
